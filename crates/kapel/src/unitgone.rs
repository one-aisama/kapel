//! Which unit folders are due for removal, folded from the journal (R-015, R-077).

use std::collections::{BTreeMap, BTreeSet};

use kapel_journal::state::STATUS_KIND;
use kapel_journal::{Event, Recorded, State};
use kapel_metrics::kind;
use kapel_model::UnitStatus;
use kapel_wire::envsessions::open_sessions;
use serde_json::json;

use crate::recover::program_event;

/// The device name of this core.
const LOCAL: &str = "local";

/// The journal event kind of folders of a unit removed on one device.
pub const FOLDERS_REMOVED: &str = "unit_folders_removed";

/// The folders of one unit that are still to be removed on one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub unit: String,
    pub device: String,
}

/// What the journal tells about the folders of one unit.
#[derive(Default)]
struct Trace<'a> {
    devices: BTreeSet<&'a str>,
    in_session: bool,
    /// The devices with a removal recorded since the latest status of the unit.
    removed: BTreeSet<&'a str>,
}

/// The record that the program removed `folders` (plain names, no paths) of `unit` on `device`; seq 0, `Core::record` sets it.
pub fn removed_event(project: &str, unit: &str, device: &str, folders: &[String]) -> Event {
    let mut event = program_event(project, FOLDERS_REMOVED, Some(unit));
    event.device = Some(device.to_string());
    event.data = Some(json!({ "folders": folders }));
    event
}

/// The removals still to do for the merged and dropped units of `project` that have no run going and no open session.
/// A removal recorded after the latest status of a unit settles its device.
pub fn due(events: &[Recorded], project: &str) -> Vec<Removal> {
    let state = State::from_events(events);
    let open: BTreeSet<String> = open_sessions(events).into_iter().map(|s| s.number).collect();
    let mut units: BTreeMap<&str, Trace<'_>> = BTreeMap::new();
    let mut going: BTreeMap<String, &str> = BTreeMap::new();
    for e in events.iter().map(Recorded::event) {
        // A return is Kapel-wide; it and a cancel name the run in their data.
        if (e.kind == kind::RUN_RETURNED || (e.kind == "run_cancelled" && e.project == project))
            && let Some(run) = e.data.as_ref().and_then(|data| data.get("run")?.as_u64())
        {
            going.remove(&run.to_string());
        }
        if e.project != project {
            continue;
        }
        if e.kind == kind::RUN_FINISHED
            && let Some(run) = &e.run
        {
            going.remove(run);
        }
        let Some(unit) = e.unit.as_deref() else { continue };
        let trace = units.entry(unit).or_default();
        let device = e.device.as_deref().filter(|device| !device.is_empty());
        match e.kind.as_str() {
            kind::RUN_STARTED => {
                trace.devices.extend(device);
                going.extend(e.run.clone().map(|run| (run, unit)));
            }
            "session_created" => {
                trace.devices.extend(device);
                trace.in_session |= e.who.session.as_ref().is_some_and(|number| open.contains(number));
            }
            STATUS_KIND => trace.removed.clear(),
            FOLDERS_REMOVED => trace.removed.extend(device),
            _ => {}
        }
    }
    let mut removals = Vec::new();
    for (unit, mut trace) in units {
        let gone = matches!(
            state.status_in(project, unit),
            Some(UnitStatus::Merged | UnitStatus::Dropped)
        );
        if !gone || trace.in_session || going.values().any(|busy| *busy == unit) {
            continue;
        }
        trace.devices.insert(LOCAL);
        removals.extend(trace.devices.difference(&trace.removed).map(|device| Removal {
            unit: unit.to_string(),
            device: (*device).to_string(),
        }));
    }
    removals
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::{Role, RunOutcome};
    use kapel_runs::run::RunId;
    use kapel_wire::runevents::{record_run_finished, record_run_started};
    use kapel_wire::session::record_created_for;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn setup(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-unitgone", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        Ok((dir, core))
    }

    fn status(core: &mut Core, unit: &str, status: &str) -> R {
        let mut event = program_event("p", STATUS_KIND, Some(unit));
        event.data = Some(json!({ "status": status }));
        core.record(event)?;
        Ok(())
    }

    /// The due removals of project "p" as "unit@device".
    fn found(core: &Core) -> Vec<String> {
        let removals = due(core.events_after(0), "p");
        removals.iter().map(|r| format!("{}@{}", r.unit, r.device)).collect()
    }

    #[test]
    fn merged_and_dropped_units_are_due_and_other_statuses_are_not() -> R {
        let (_dir, mut core) = setup("status")?;
        status(&mut core, "U-1", "merged")?;
        status(&mut core, "U-2", "dropped")?;
        status(&mut core, "U-3", "running")?;
        status(&mut core, "U-4", "stuck")?;
        assert_eq!(found(&core), ["U-1@local", "U-2@local"]);
        assert_eq!(due(core.events_after(0), "other"), []);
        Ok(())
    }

    #[test]
    fn a_going_run_holds_the_unit_and_its_device_is_found() -> R {
        let (_dir, mut core) = setup("run")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "a")?;
        record_run_started(&mut core, "p", RunId(2), "U-1", "local")?;
        record_run_started(&mut core, "p", RunId(3), "U-1", "b")?;
        status(&mut core, "U-1", "merged")?;
        record_run_finished(&mut core, "p", RunId(1), "U-1", Some("a"), RunOutcome::Green)?;
        let mut returned = program_event("", kind::RUN_RETURNED, None);
        returned.data = Some(json!({"run": 2}));
        core.record(returned)?;
        assert!(found(&core).is_empty());
        let mut cancelled = program_event("p", "run_cancelled", Some("U-1"));
        cancelled.data = Some(json!({"run": 3}));
        core.record(cancelled)?;
        assert_eq!(found(&core), ["U-1@a", "U-1@b", "U-1@local"]);
        Ok(())
    }

    #[test]
    fn an_open_session_holds_the_unit_and_its_device_is_found() -> R {
        let (_dir, mut core) = setup("session")?;
        let record = serde_json::from_value(json!({
            "number": "1", "device": "c", "folder": "f", "role": Role::Executor, "model": "m",
            "effort": "low", "permissions": "default", "system": {"name": "s", "package_version": "1"},
            "variant": "executor", "resumes": null,
        }))?;
        record_created_for(&mut core, &record, "p", "U-1")?;
        status(&mut core, "U-1", "dropped")?;
        assert!(found(&core).is_empty());
        for kind in ["session_init", "session_dropped"] {
            let mut event = program_event("p", kind, None);
            event.who.session = Some("1".into());
            core.record(event)?;
        }
        assert_eq!(found(&core), ["U-1@c", "U-1@local"]);
        Ok(())
    }

    #[test]
    fn a_journaled_removal_drops_its_entry_until_the_unit_is_merged_again() -> R {
        let (_dir, mut core) = setup("removed")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "a")?;
        record_run_finished(&mut core, "p", RunId(1), "U-1", Some("a"), RunOutcome::Green)?;
        status(&mut core, "U-1", "merged")?;
        status(&mut core, "U-2", "merged")?;
        let folders = ["U-1".to_string(), "U-1.base".to_string()];
        let removed = removed_event("p", "U-1", "a", &folders);
        assert_eq!(removed.who.role, Role::Program);
        assert_eq!(removed.data, Some(json!({"folders": ["U-1", "U-1.base"]})));
        core.record(removed)?;
        core.record(removed_event("other", "U-1", "local", &folders))?;
        assert_eq!(found(&core), ["U-1@local", "U-2@local"]);
        core.record(removed_event("p", "U-1", "local", &folders))?;
        assert_eq!(found(&core), ["U-2@local"]);
        status(&mut core, "U-1", "merged")?;
        assert_eq!(found(&core), ["U-1@a", "U-1@local", "U-2@local"]);
        Ok(())
    }
}
