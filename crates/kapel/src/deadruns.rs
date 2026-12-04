//! Closes the queued line runs of units that left the status running, since the driver never starts them (R-068).

use kapel_core::core::{Core, CoreError};
use kapel_journal::{Recorded, State};
use kapel_metrics::kind;
use kapel_model::{RunOutcome, UnitStatus};
use kapel_wire::linestart::queued_runs;
use kapel_wire::runevents::record_run_finished;
use std::collections::{BTreeMap, BTreeSet};

/// Finishes with no result every queued run of every unit of `project` whose status is no longer running. A unit
/// without a status is left alone, and so is a run that belongs to no unit.
pub fn close(core: &mut Core, project: &str) -> Result<(), CoreError> {
    let events = core.events_after(0);
    let state = State::from_events(events);
    let left = |unit: &&str| {
        let status = state.status_in(project, unit);
        status.is_some_and(|status| status != UnitStatus::Running)
    };
    let dead: Vec<_> = unended(events, project)
        .into_iter()
        .filter(left)
        .flat_map(|unit| {
            let runs = queued_runs(events, project, unit).into_iter();
            runs.map(move |run| (run, unit.to_owned()))
        })
        .collect();
    for (run, unit) in dead {
        record_run_finished(core, project, run, &unit, None, RunOutcome::NoResult)?;
    }
    Ok(())
}

/// The units with a queued run that neither started nor finished: only these can have a queued run, so that a
/// turn does not search the whole journal once for every unit it ever queued.
fn unended<'a>(events: &'a [Recorded], project: &str) -> BTreeSet<&'a str> {
    let mut open = BTreeMap::new();
    for event in events.iter().map(Recorded::event).filter(|e| e.project == project) {
        let Some(run) = event.run.as_deref() else { continue };
        match (event.kind.as_str(), event.unit.as_deref()) {
            (kind::RUN_QUEUED, Some(unit)) => {
                open.insert(run, unit);
            }
            (kind::RUN_STARTED | kind::RUN_FINISHED, _) => {
                open.remove(run);
            }
            _ => {}
        }
    }
    open.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devbeat::LocalAlive;
    use crate::devdesk::DeviceDesk;
    use crate::recover::program_event;
    use crate::testdir::TestDir;
    use kapel_journal::Event;
    use kapel_metrics::settings::Settings;
    use kapel_runs::run::{Os, Requirements, RunId, RunKind};
    use kapel_wire::inbox::waiting_from_events;
    use kapel_wire::runevents::{record_run_queued, record_run_queued_with};
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn open(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-deadruns", name)?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    fn set_status(core: &mut Core, unit: &str, status: UnitStatus) -> R {
        let mut event = program_event("p", "status", Some(unit));
        event.data = Some(json!({"status": status}));
        core.record(event)?;
        Ok(())
    }

    #[test]
    fn only_the_runs_of_units_that_left_running_are_closed_and_only_once() -> R {
        let (_dir, mut core) = open("closed")?;
        let units = [
            ("U-1", Some(UnitStatus::Done)),
            ("U-2", Some(UnitStatus::Merged)),
            ("U-3", Some(UnitStatus::Stuck)),
            ("U-4", Some(UnitStatus::Running)),
            ("U-5", None),
        ];
        for (run, (unit, status)) in (1..).zip(units) {
            record_run_queued(&mut core, "p", RunId(run), unit)?;
            if let Some(status) = status {
                set_status(&mut core, unit, status)?;
            }
        }
        // A full run belongs to no unit.
        let full = Event {
            run: Some("6".into()),
            ..program_event("p", kind::RUN_QUEUED, None)
        };
        core.record(full)?;
        let before = core.events_after(0).len();
        close(&mut core, "p")?;
        let closed: Vec<_> = core.events_after(0).iter().skip(before).map(Recorded::event).collect();
        let seen: Vec<_> = closed
            .iter()
            .map(|e| {
                (
                    e.kind.as_str(),
                    e.unit.as_deref(),
                    e.run.as_deref(),
                    e.outcome,
                    e.device.as_deref(),
                )
            })
            .collect();
        let want = [("U-1", "1"), ("U-2", "2"), ("U-3", "3")].map(|(unit, run)| {
            (
                kind::RUN_FINISHED,
                Some(unit),
                Some(run),
                Some(RunOutcome::NoResult),
                None,
            )
        });
        assert_eq!(seen, want);
        assert_eq!(queued_runs(core.events_after(0), "p", "U-4"), [RunId(4)]);
        assert_eq!(queued_runs(core.events_after(0), "p", "U-5"), [RunId(5)]);
        let after = core.events_after(0).len();
        close(&mut core, "p")?;
        assert_eq!(core.events_after(0).len(), after);
        Ok(())
    }

    #[test]
    fn both_queued_runs_of_a_done_unit_are_closed_in_one_call() -> R {
        let (_dir, mut core) = open("two")?;
        for run in [1, 2] {
            record_run_queued(&mut core, "p", RunId(run), "U-1")?;
        }
        set_status(&mut core, "U-1", UnitStatus::Done)?;
        let before = core.events_after(0).len();
        close(&mut core, "p")?;
        let closed = core.events_after(0).iter().skip(before).map(Recorded::event);
        let seen: Vec<_> = closed.map(|e| (e.kind.as_str(), e.run.as_deref())).collect();
        assert_eq!(seen, ["1", "2"].map(|run| (kind::RUN_FINISHED, Some(run))));
        assert!(queued_runs(core.events_after(0), "p", "U-1").is_empty());
        Ok(())
    }

    #[test]
    fn the_desk_withdraws_the_device_question_of_a_closed_run() -> R {
        let (_dir, mut core) = open("question")?;
        set_status(&mut core, "U-1", UnitStatus::Running)?;
        let windows = Requirements {
            os: Some(Os::Windows),
            ..Requirements::default()
        };
        record_run_queued_with(&mut core, "p", RunId(1), "U-1", RunKind::Short, &windows)?;
        let mut desk = DeviceDesk::open(&mut core, "p", Box::new(LocalAlive))?;
        let settings = Settings::default();
        desk.tick(&mut core, &settings, 5)?;
        let asked = waiting_from_events(core.events_after(0));
        assert_eq!(
            asked.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
            ["device-for-run-1"]
        );
        set_status(&mut core, "U-1", UnitStatus::Done)?;
        close(&mut core, "p")?;
        desk.tick(&mut core, &settings, 15)?;
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        assert!(desk.mirror.list.runs().is_empty());
        Ok(())
    }
}
