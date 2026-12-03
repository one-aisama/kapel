//! The sub-center desk: starts a sub-center for the next scope of the queue and stops the ended ones (R-016, R-039).

use std::collections::HashSet;

use kapel_core::core::Core;
use kapel_plan::{PlanFile, UsageDecision, UsageReading, decide};
use kapel_project::localproject::LocalProject;
use kapel_sessions::{SessionState, created_event};
use kapel_wire::buildloop::Signal;
use kapel_wire::scopequeue::{live_subcenters, next_scope};
use kapel_wire::session::registry_of;
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::subcenterreport::{EndReason, ended, record_reports};
use serde_json::json;

use crate::host::Host;

/// The start of the next sub-center, if the project has a center and the queue gives a scope now.
pub fn next_start(core: &Core, project: &LocalProject, plan: &PlanFile, reading: UsageReading) -> Option<Signal> {
    project.roles.center.as_ref()?;
    let settings = settings_from_events(core.events_after(0), &project.name).ok()?;
    next_scope(core, &project.name, plan, &settings, reading).map(Signal::StartSubcenter)
}

/// Records the report of every ended sub-center, at the usage stop threshold of every live one, closes its session
/// and records its end (R-016, R-039).
pub fn stop_ended(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    host: &Host,
    reading: UsageReading,
    finished: &mut HashSet<String>,
) -> Result<(), String> {
    let settings = settings_from_events(core.events_after(0), project).map_err(|e| e.to_string())?;
    let stop = settings.get("usage_stop_percent");
    let stop = stop.and_then(|value| u32::try_from(value).ok()).unwrap_or(99);
    let ends = match decide(reading, stop) {
        UsageDecision::Stop => (live_subcenters(core, project).into_iter())
            .map(|number| (number, EndReason::UsageStop))
            .collect(),
        UsageDecision::Proceed => ended(core, project, plan),
    };
    record_reports(core, project, plan, &ends).map_err(|e| e.to_string())?;
    for (number, reason) in ends {
        host.close(&number);
        let registry = registry_of(core);
        let Some(entry) = registry.get(&number) else { continue };
        let mut end = created_event(&entry.record, project);
        // Only a working session can finish; one that waits or has not started ends another way.
        end.kind = match entry.state {
            Some(SessionState::Working) => "session_result",
            Some(_) => "session_dropped",
            None => "session_start_rejected",
        }
        .into();
        end.data = json!({"session": number, "is_error": false, "reason": reason.name()});
        core.record(end.into_event(0)).map_err(|e| e.to_string())?;
        finished.insert(number);
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use crate::drive::Driver;
    use crate::serve::{ServeOptions, build_driver, tests::Dir, tests::sample};
    use kapel_core::core::Core;
    use kapel_journal::Recorded;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::MoveProof;
    use kapel_sessions::SessionState;
    use kapel_wire::session::registry_of;
    use serde_json::json;
    use std::time::{Duration, Instant};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A driver of a sample project with a center, a plan of three items and `script` as its claude.
    fn desk(case: &str, script: &str) -> Result<(Dir, Core, Driver), Box<dyn std::error::Error>> {
        let (dir, repo) = sample(case)?;
        let project = repo.join(".kapel/project.toml");
        let text = std::fs::read_to_string(&project)?;
        std::fs::write(
            &project,
            text + "roles.center = { model = \"model-c\", effort = \"low\" }\n",
        )?;
        let mut plan = String::from("wave = 1\n");
        for n in 1..=3 {
            plan += &format!("[[item]]\nid = \"P-{n}\"\ntitle = \"t\"\nparent = [\"R-001\"]\nwave = 1\n");
            plan += &format!("[[unit]]\nid = \"U-{n}\"\nitem = \"P-{n}\"\ntitle = \"t\"\n");
            plan += "files = [\"a.rs\"]\nsize = 5\ncheck = \"c\"\nwhat = \"w\"\n";
        }
        std::fs::write(repo.join("plan.toml"), plan)?;
        let claude = dir.0.join("claude");
        // A child writes the script: no handle of this process can keep it busy when it is run.
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = std::process::Command::new("sh");
        assert!(sh.args(["-c", write, "sh", script]).arg(&claude).status()?.success());
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let options = ServeOptions {
            project: repo,
            config_text: "usage_assumed_percent = 10".into(),
            claude: claude.to_string_lossy().into_owned(),
        };
        let driver = build_driver(&mut core, options)?;
        Ok((dir, core, driver))
    }

    fn count(core: &Core, kind: &str) -> usize {
        let events = core.events_after(0).iter();
        events.filter(|r| r.event().kind == kind).count()
    }

    #[test]
    fn of_a_plan_of_three_items_two_subcenters_are_started() -> R {
        let (_dir, mut core, mut driver) = desk("subdesk", "#!/bin/sh\ncat > /dev/null\n")?;
        for started in [1, 2, 2, 2] {
            let results = format!("{:?}", driver.turn(&mut core));
            assert_eq!(count(&core, "subcenter_scope"), started, "{results}");
        }
        Ok(())
    }

    /// A stand-in claude that notes its process, shows its init line and reads until its input ends.
    const STARTED: &str = r#"#!/bin/sh
echo $$ >> "$0.pids"
echo '{"type":"system","subtype":"init","session_id":"s","model":"model-c"}'
exec cat > /dev/null
"#;

    fn turn_until(core: &mut Core, driver: &mut Driver, done: impl Fn(&Core) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(core) && Instant::now() < deadline {
            driver.turn(core);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(done(core), "{:#?}", core.events_after(0));
    }

    /// The sessions and reasons of the reports, in journal order.
    fn reports(core: &Core) -> Vec<(String, String)> {
        let events = core.events_after(0).iter().map(Recorded::event);
        let data = events
            .filter(|e| e.kind == "subcenter_report")
            .filter_map(|e| e.data.as_ref());
        let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
        data.map(|d| (text(&d["session"]), text(&d["reason"]))).collect()
    }

    #[test]
    fn an_ended_subcenter_is_stopped_and_at_the_threshold_all_are() -> R {
        let (dir, mut core, mut driver) = desk("subdesk-stop", STARTED)?;
        turn_until(&mut core, &mut driver, |core| count(core, "session_init") == 2);
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let (to, who) = (UnitStatus::Dropped, Role::Center);
        kapel_wire::status::record_move_in(&mut core, "demo", "U-1", to, who, &proof).map_err(|e| format!("{e:?}"))?;
        turn_until(&mut core, &mut driver, |core| count(core, "session_init") == 3);
        let first = reports(&core);
        assert!(
            matches!(first.as_slice(), [(_, reason)] if reason == "scope_done"),
            "{first:?}"
        );
        let mut limit = crate::recover::program_event("demo", "rate_limit", None);
        limit.data = Some(json!({"kind": "five_hour", "status": "rejected", "resets_at": u64::MAX}));
        core.record(limit)?;
        for _ in 0..3 {
            driver.turn(&mut core);
        }
        let all = reports(&core);
        let reasons: Vec<&str> = all.iter().map(|(_, reason)| reason.as_str()).collect();
        assert_eq!(reasons, ["scope_done", "usage_stop", "usage_stop"]);
        assert_eq!(count(&core, "subcenter_scope"), 3);
        let registry = registry_of(&core);
        for (number, _) in &all {
            let state = registry.get(number).and_then(|entry| entry.state);
            assert_eq!(state, Some(SessionState::Finished), "{number}");
        }
        assert!(registry.anomalies().is_empty());
        let pids = std::fs::read_to_string(dir.0.join("claude.pids"))?;
        assert_eq!(pids.lines().count(), 3);
        let alive = format!(
            "for p in {}; do kill -0 $p 2>/dev/null && exit 0; done; exit 1",
            pids.replace('\n', " ")
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while std::process::Command::new("sh")
            .args(["-c", &alive])
            .status()?
            .success()
        {
            assert!(Instant::now() < deadline, "a closed sub-center still runs");
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }
}
