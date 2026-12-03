//! What the feed does about a line lost with its device: its sessions are closed, its unit retried (R-063, R-064, R-115).

use std::collections::HashSet;

use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_metrics::settings::Settings;
use kapel_model::Role;
use kapel_sessions::Registry;
use kapel_wire::buildloop::Signal;
use kapel_wire::settingslog::settings_from_events;

use crate::devbeat::Alive;
use crate::host::{Host, Tag};
use crate::lostline::{LostLine, broken_connection, settle_lost};

/// Settles the lost lines of the project and closes the host sessions of their units on the lost devices; they are
/// marked finished, so their end gives no signal. A retried unit is given out by the resume; one that used up its
/// retries gives NoHandIn.
pub fn signals(core: &mut Core, project: &str, host: &Host, finished: &mut HashSet<String>) -> Vec<Signal> {
    let name = "device_loss_retries";
    let retries = settings_from_events(core.events_after(0), project)
        .ok()
        .and_then(|settings| settings.get(name))
        .or_else(|| Settings::default_of(name))
        .unwrap_or_default();
    let lines = match settle_lost(core, project, retries) {
        Ok(lines) => lines,
        Err(error) => {
            eprintln!("kapel: the lost lines are not settled: {error}");
            return Vec::new();
        }
    };
    let mut signals = Vec::new();
    for line in lines {
        let (unit, device, given_up) = match line {
            LostLine::Retry { unit, device } => (unit, device, false),
            LostLine::GiveUp { unit, device } => (unit, device, true),
        };
        for number in live_sessions(core.events_after(0), project, &unit, &device) {
            host.close(&number);
            finished.insert(number);
        }
        if given_up {
            signals.push(Signal::NoHandIn { unit });
        }
    }
    signals
}

/// Tells whether a session that ended before its turn did was cut off from its remote device, and then returns its run
/// as a broken connection, for `signals` to retry (R-063, R-064). An executor session that dropped is cut off whether or
/// not its device answers, so it is not probed; one `rejected` by its pin, and one of another role, only when the device
/// is silent. A reviewer is never cut off: a handed-in run is not retried, so its review has to be answered.
pub fn cut_off(
    core: &mut Core,
    project: &str,
    tag: &Tag,
    rejected: bool,
    alive: Option<&mut (dyn Alive + Send + 'static)>,
) -> bool {
    let device = tag.record.device.as_str();
    if tag.record.role == Role::Reviewer || device == "local" {
        return false;
    }
    let dropped = tag.record.role == Role::Executor && !rejected;
    if !dropped && alive.is_none_or(|alive| alive.alive(device)) {
        return false;
    }
    broken_connection(core, project, &tag.unit, device).unwrap_or_else(|error| {
        eprintln!("kapel: the broken connection is not recorded: {error}");
        false
    })
}

/// The numbers of the sessions of the unit on the device that have not ended.
fn live_sessions(events: &[Recorded], project: &str, unit: &str, device: &str) -> Vec<String> {
    let of_unit = |number: &str| {
        (events.iter().map(Recorded::event))
            .any(|e| e.who.session.as_deref() == Some(number) && e.unit.as_deref() == Some(unit))
    };
    (Registry::from_events(events).list().into_iter())
        .filter(|entry| entry.project == project && entry.record.device == device)
        .filter(|entry| !entry.state.is_some_and(|state| state.is_terminal()))
        .map(|entry| entry.record.number.clone())
        .filter(|number| of_unit(number))
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::drive::Feed;
    use crate::feed::{FeedParts, LocalFeed};
    use crate::host::Seen;
    use crate::recover::program_event;
    use crate::resume::Resume;
    use crate::sessiontask::Pin;
    use crate::sessiontask::tests::launching;
    use kapel_metrics::kind;
    use kapel_model::RunOutcome;
    use kapel_runs::outcome::DEVICE_LOST;
    use kapel_runs::run::RunId;
    use kapel_wire::runevents::{record_run_queued, record_run_started};
    use kapel_wire::session::record_created_for;
    use kapel_wire::settingslog::change_setting;
    use serde_json::json;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    type R = Result<(), Box<dyn std::error::Error>>;

    const PLAN: &str = "wave = 1\n[[unit]]\nid='U-001'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    /// A fresh journal and host where session 7 works on run 1 of running unit U-001; the run is not lost yet.
    fn setup(name: &str) -> Result<(Core, Host), Box<dyn std::error::Error>> {
        let mut core = running(name)?;
        let session = launching("sh")?;
        record_created_for(&mut core, &session.tag.record, "p", "U-001")?;
        let host = Host::new()?;
        host.launch(session)?;
        Ok((core, host))
    }

    /// A fresh journal where run 1 of running unit U-001 is on device-a.
    fn running(name: &str) -> Result<Core, Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-lostfeed-{}-{name}.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        let mut core = Core::open(&path)?;
        let mut status = program_event("p", "status", Some("U-001"));
        status.data = Some(json!({"status": "running"}));
        core.record(status)?;
        record_run_queued(&mut core, "p", RunId(1), "U-001")?;
        record_run_started(&mut core, "p", RunId(1), "U-001", "device-a")?;
        Ok(core)
    }

    /// A stand-in sign of life with a fixed answer.
    struct Answers(bool);

    impl Alive for Answers {
        fn alive(&mut self, _device: &str) -> bool {
            self.0
        }
    }

    fn returned(core: &Core) -> bool {
        (core.events_after(0).iter()).any(|r| r.event().kind == kind::RUN_RETURNED)
    }

    fn lose(core: &mut Core) -> R {
        let mut returned = program_event("", kind::RUN_RETURNED, None);
        returned.device = Some("device-a".into());
        returned.data = Some(json!({"run": 1, "cause": DEVICE_LOST}));
        core.record(returned)?;
        Ok(())
    }

    fn closed(host: &Host) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if host.drain().iter().any(|event| matches!(event.seen, Seen::Closed(_))) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn a_retried_unit_has_its_session_closed_and_is_given_out_by_a_recovered_resume() -> R {
        let (mut core, host) = setup("retry")?;
        let plan = kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let (mut resume, mut finished) = (Resume::default(), HashSet::new());
        // The resume recovers on an empty journal, so it has recovered before the device is lost.
        let path = std::env::temp_dir().join(format!("kapel-lostfeed-{}-empty.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        assert!(resume.signals(&mut Core::open(&path)?, "p", &plan).is_empty());
        lose(&mut core)?;
        assert!(signals(&mut core, "p", &host, &mut finished).is_empty());
        assert_eq!(finished, HashSet::from(["7".to_owned()]));
        assert!(closed(&host));
        let rework = Signal::Rework { unit: "U-001".into() };
        assert_eq!(resume.signals(&mut core, "p", &plan), [rework]);
        Ok(())
    }

    #[test]
    fn a_unit_out_of_retries_has_its_session_closed_and_gives_no_hand_in() -> R {
        let (mut core, host) = setup("giveup")?;
        let mut settings = Settings::default();
        let name = "device_loss_retries";
        change_setting(&mut core, &mut settings, "p", name, 0, "owner", "none", 1)?;
        lose(&mut core)?;
        let mut finished = HashSet::new();
        let unit = "U-001".to_owned();
        assert_eq!(
            signals(&mut core, "p", &host, &mut finished),
            [Signal::NoHandIn { unit }]
        );
        assert_eq!(finished, HashSet::from(["7".to_owned()]));
        assert!(closed(&host));
        Ok(())
    }

    #[test]
    fn a_reviewer_a_local_session_and_a_rejected_one_of_an_answering_device_are_not_cut_off() -> R {
        let mut core = running("cutoff")?;
        let mut tag = launching("sh")?.tag;
        assert!(!cut_off(&mut core, "p", &tag, true, None));
        assert!(!cut_off(&mut core, "p", &tag, true, Some(&mut Answers(true))));
        tag.record.role = Role::Reviewer;
        assert!(!cut_off(&mut core, "p", &tag, false, Some(&mut Answers(false))));
        (tag.record.role, tag.record.device) = (Role::Executor, "local".into());
        record_run_started(&mut core, "p", RunId(1), "U-001", "local")?;
        assert!(!cut_off(&mut core, "p", &tag, false, Some(&mut Answers(false))));
        assert!(!returned(&core));
        Ok(())
    }

    #[test]
    fn a_feed_retries_a_dropped_session_and_a_rejected_one_only_when_its_device_is_silent() -> R {
        let project = r#"
            name = "p"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            roles.executor = { model = "model-a", effort = "medium" }
            roles.reviewer = { model = "model-b", effort = "high" }
        "#;
        for (answers, rejected) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut core = running(&format!("feed-{answers}-{rejected}"))?;
            let host = Arc::new(Host::new()?);
            let dir = std::env::temp_dir().join(format!("kapel-lostfeed-{}-no-repo", std::process::id()));
            let mut feed = LocalFeed::new(FeedParts {
                repo: dir.clone(),
                units: dir.join("units"),
                project: kapel_project::localproject::parse_project(project)?,
                plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
                host: host.clone(),
                limiter: toml::from_str("")?,
                assumed: None,
            })
            .with_alive(Box::new(Answers(answers)));
            // The first call recovers a restart: it comes before the session exists.
            let mut given = feed.signals(&mut core);
            let mut session = launching("sh")?;
            // The pin judges the init line of the usual stand-in; the other one reads both input lines and just ends.
            if rejected {
                session.pin = Some(Pin {
                    version: Some("9.9".into()),
                    required: Vec::new(),
                });
            } else {
                session.args = vec!["-c".into(), "read -r line; read -r line".into()];
            }
            record_created_for(&mut core, &session.tag.record, "p", "U-001")?;
            host.launch(session)?;
            let deadline = Instant::now() + Duration::from_secs(10);
            while !feed.finished.contains("7") && Instant::now() < deadline {
                given.extend(feed.signals(&mut core));
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(feed.finished.contains("7"));
            given.extend(feed.signals(&mut core));
            let no_result = (core.events_after(0).iter().map(Recorded::event))
                .any(|e| e.kind == kind::RUN_FINISHED && e.outcome == Some(RunOutcome::NoResult));
            let kinds = |kind: &str| core.events_after(0).iter().any(|r| r.event().kind == kind);
            assert_eq!(kinds("session_start_rejected"), rejected);
            let broken = !rejected || !answers;
            assert_eq!((returned(&core), no_result), (broken, broken));
            let unit = "U-001".to_owned();
            let counted = if broken {
                Vec::new()
            } else {
                vec![Signal::NoHandIn { unit }]
            };
            assert_eq!(given, counted);
        }
        Ok(())
    }
}
