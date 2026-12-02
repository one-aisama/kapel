//! What the feed does about a line lost with its device: its sessions are closed, its unit retried (R-063, R-064, R-115).

use std::collections::HashSet;

use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_metrics::settings::Settings;
use kapel_sessions::Registry;
use kapel_wire::buildloop::Signal;
use kapel_wire::settingslog::settings_from_events;

use crate::host::Host;
use crate::lostline::{LostLine, settle_lost};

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
    use crate::host::Seen;
    use crate::recover::program_event;
    use crate::sessiontask::tests::launching;
    use kapel_metrics::kind;
    use kapel_runs::outcome::DEVICE_LOST;
    use kapel_runs::run::RunId;
    use kapel_wire::runevents::{record_run_queued, record_run_started};
    use kapel_wire::session::record_created_for;
    use serde_json::json;
    use std::time::{Duration, Instant};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A fresh journal and host where session 7 works on run 1 of running unit U-001; the run is not lost yet.
    fn setup(name: &str) -> Result<(Core, Host), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-lostfeed-{}-{name}.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        let mut core = Core::open(&path)?;
        let mut status = program_event("p", "status", Some("U-001"));
        status.data = Some(json!({"status": "running"}));
        core.record(status)?;
        record_run_queued(&mut core, "p", RunId(1), "U-001")?;
        record_run_started(&mut core, "p", RunId(1), "U-001", "device-a")?;
        let session = launching("sh")?;
        record_created_for(&mut core, &session.tag.record, "p", "U-001")?;
        let host = Host::new()?;
        host.launch(session)?;
        Ok((core, host))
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
    fn a_retried_unit_has_its_session_closed_and_marked_finished_and_gives_no_signal() -> R {
        let (mut core, host) = setup("retry")?;
        let mut finished = HashSet::new();
        lose(&mut core)?;
        assert!(signals(&mut core, "p", &host, &mut finished).is_empty());
        assert_eq!(finished, HashSet::from(["7".to_owned()]));
        assert!(closed(&host));
        Ok(())
    }
}
