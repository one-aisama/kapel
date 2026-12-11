//! The unit gate of a handed-in commit and the merge gates of units, rollbacks and reverts as entries of the common run list (R-065).

use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded};
use kapel_metrics::kind;
use kapel_metrics::settings::Settings;
use kapel_model::RunOutcome;
use kapel_runs::run::{RunId, RunKind};
use kapel_wire::runevents::next_run_id;
use kapel_wire::settingslog::settings_from_events;
use serde_json::{Value, json};

use crate::recover::program_event;

/// The mark in the data of the run events that tells a unit gate run.
const MARK: &str = "gate";
/// The mark of a merge gate run: its own, so that neither owner ends the live run of the other.
const MERGE_MARK: &str = "merge_gate";
/// The mark of the merge gate run of a rollback (R-082), apart for the same reason.
const ROLLBACK_MARK: &str = "rollback_gate";
/// The mark of the check of the revert of a guilty merge (R-078), apart for the same reason.
const REVERT_MARK: &str = "revert_gate";
/// The mark of the check of a bisection (R-078), apart for the same reason.
const BISECT_MARK: &str = "bisect_gate";

/// A run event of a gate. It has no unit in the envelope: the open run of a unit is its line.
fn event(project: &str, kind: &str, run: RunId, data: Value) -> Event {
    Event {
        run: Some(run.0.to_string()),
        data: Some(data),
        ..program_event(project, kind, None)
    }
}

/// Records that the unit gate of `unit` is queued and started on `device`, under a fresh run number.
pub fn begin(core: &mut Core, project: &str, unit: &str, device: &str) -> Result<RunId, CoreError> {
    let run_kind = gate_kind(core.events_after(0), project);
    queue(core, project, (unit, device), (MARK, run_kind))
}

/// Short when the last finished unit gate run of the project took at most short_run_seconds, long when longer
/// or without a past run (R-049).
fn gate_kind(events: &[Recorded], project: &str) -> RunKind {
    let setting = settings_from_events(events, project)
        .ok()
        .and_then(|settings| settings.get("short_run_seconds"))
        .or_else(|| Settings::default_of("short_run_seconds"));
    let limit_ms = setting.unwrap_or_default().saturating_mul(1000);
    let own = |r: &&Recorded, kind: &str| r.event().project == project && r.event().kind == kind;
    let gate = |r: &&Recorded| r.event().data.as_ref().is_some_and(|d| d[MARK] == true);
    let mut newest = events.iter().rev();
    let took = newest
        .find(|r| own(r, kind::RUN_FINISHED) && gate(r))
        .and_then(|finished| {
            let started = newest.find(|r| own(r, kind::RUN_STARTED) && r.event().run == finished.event().run)?;
            Some(finished.at_ms().saturating_sub(started.at_ms()))
        });
    match took {
        Some(took) if took <= limit_ms => RunKind::Short,
        _ => RunKind::Long,
    }
}

/// [`begin`] for the merge gate of `unit`, which holds other work.
pub fn begin_merge(core: &mut Core, project: &str, unit: &str, device: &str) -> Result<RunId, CoreError> {
    queue(core, project, (unit, device), (MERGE_MARK, RunKind::HoldsOtherWork))
}

/// [`begin_merge`] for the merge that takes a version back (R-082).
pub fn begin_rollback(core: &mut Core, project: &str, unit: &str, device: &str) -> Result<RunId, CoreError> {
    queue(core, project, (unit, device), (ROLLBACK_MARK, RunKind::HoldsOtherWork))
}

/// [`begin_merge`] for the check of the revert of the guilty merge of `unit` (R-078).
pub fn begin_revert(core: &mut Core, project: &str, unit: &str, device: &str) -> Result<RunId, CoreError> {
    queue(core, project, (unit, device), (REVERT_MARK, RunKind::HoldsOtherWork))
}

/// [`begin_merge`] for the check of a bisection: it belongs to a snapshot, so the unit stays empty text.
pub fn begin_bisect(core: &mut Core, project: &str, device: &str) -> Result<RunId, CoreError> {
    queue(core, project, ("", device), (BISECT_MARK, RunKind::HoldsOtherWork))
}

fn queue(
    core: &mut Core,
    project: &str,
    (unit, device): (&str, &str),
    (mark, run_kind): (&str, RunKind),
) -> Result<RunId, CoreError> {
    core.batch(|core| {
        let run = next_run_id(core.events_after(0));
        let mut data = json!({"kind": run_kind, "unit": unit, mark: true});
        if let Some(session) = handed_in_by(core.events_after(0), project, unit) {
            data["session"] = session;
        }
        core.record(event(project, kind::RUN_QUEUED, run, data.clone()))?;
        let mut started = event(project, kind::RUN_STARTED, run, data);
        started.device = Some(device.to_owned());
        core.record(started)?;
        Ok(run)
    })
}

/// The session of the latest hand-in of `unit`: the one that started its gate runs (R-016).
fn handed_in_by(events: &[Recorded], project: &str, unit: &str) -> Option<Value> {
    let mut own = events.iter().rev().map(Recorded::event);
    let handed = own.find(|e| {
        e.kind == "result_handed_in" && e.project == project && e.data.as_ref().is_some_and(|d| d["unit"] == unit)
    })?;
    handed.data.as_ref()?.get("session").cloned()
}

/// Records that the gate run finished with `outcome`.
pub fn end(core: &mut Core, project: &str, run: RunId, outcome: RunOutcome) -> Result<(), CoreError> {
    let mut finished = event(project, kind::RUN_FINISHED, run, Value::Null);
    let mut own = core.events_after(0).iter().rev().map(Recorded::event);
    let started = own.find(|e| e.kind == kind::RUN_STARTED && e.run == finished.run);
    finished.device = started.and_then(|e| e.device.clone());
    // The mark of the owner goes on to the finish.
    finished.data = started.and_then(|e| e.data.clone());
    finished.outcome = Some(outcome);
    core.record(finished).map(drop)
}

/// Ends with no result every unit gate run of the project that is still open: its gate died with the previous process.
pub fn end_left(core: &mut Core, project: &str) -> Result<(), CoreError> {
    sweep(core, project, MARK)
}

/// [`end_left`] for the merge gate runs.
pub fn end_left_merges(core: &mut Core, project: &str) -> Result<(), CoreError> {
    sweep(core, project, MERGE_MARK)
}

/// [`end_left`] for the rollback merge gate runs.
pub fn end_left_rollbacks(core: &mut Core, project: &str) -> Result<(), CoreError> {
    sweep(core, project, ROLLBACK_MARK)
}

/// [`end_left`] for the revert check runs.
pub fn end_left_reverts(core: &mut Core, project: &str) -> Result<(), CoreError> {
    sweep(core, project, REVERT_MARK)
}

/// [`end_left`] for the bisection check runs.
pub fn end_left_bisects(core: &mut Core, project: &str) -> Result<(), CoreError> {
    sweep(core, project, BISECT_MARK)
}

fn sweep(core: &mut Core, project: &str, mark: &str) -> Result<(), CoreError> {
    let own = core.events_after(0).iter().map(Recorded::event);
    let own: Vec<&Event> = own.filter(|e| e.project == project).collect();
    let gate = |e: &&&Event| e.kind == kind::RUN_QUEUED && e.data.as_ref().is_some_and(|d| d[mark] == true);
    let finished = |run: &Option<String>| own.iter().any(|e| e.kind == kind::RUN_FINISHED && e.run == *run);
    let left: Vec<RunId> = (own.iter().filter(gate))
        .filter(|e| !finished(&e.run))
        .filter_map(|e| e.run.as_deref()?.parse().ok().map(RunId))
        .collect();
    core.batch(|core| {
        left.into_iter()
            .try_for_each(|run| end(core, project, run, RunOutcome::NoResult))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runmirror::RunMirror;
    use kapel_wire::settingslog::change_setting;

    use kapel_model::testdir::TestDir;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn running(core: &Core) -> Vec<RunId> {
        RunMirror::from_events(core.events_after(0), "p").list.running_on("d")
    }

    fn open_core(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new(&format!("gaterun-{name}"))?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    /// The kind in the data of the queue event of `run`.
    fn queued_kind(core: &Core, run: RunId) -> Option<Value> {
        let mut events = core.events_after(0).iter().map(Recorded::event);
        let queued = events.find(|e| e.kind == kind::RUN_QUEUED && e.run == Some(run.0.to_string()));
        queued.and_then(|e| e.data.as_ref()).map(|d| d["kind"].clone())
    }

    #[test]
    fn a_unit_gate_is_long_without_a_past_run_and_short_after_a_fast_one() -> R {
        let (_dir, mut core) = open_core("kind-fast")?;
        let first = begin(&mut core, "p", "U-1", "d")?;
        assert_eq!(queued_kind(&core, first), Some(json!(RunKind::Long)));
        end(&mut core, "p", first, RunOutcome::Green)?;
        let second = begin(&mut core, "p", "U-2", "d")?;
        assert_eq!(queued_kind(&core, second), Some(json!(RunKind::Short)));
        let other = begin(&mut core, "q", "U-3", "d")?;
        assert_eq!(queued_kind(&core, other), Some(json!(RunKind::Long)));
        Ok(())
    }

    #[test]
    fn a_unit_gate_is_long_when_the_past_one_took_more_than_the_setting() -> R {
        let (_dir, mut core) = open_core("kind-slow")?;
        let mut settings = Settings::default();
        change_setting(
            &mut core,
            &mut settings,
            "p",
            "short_run_seconds",
            0,
            "owner",
            "test",
            1,
        )?;
        let first = begin(&mut core, "p", "U-1", "d")?;
        std::thread::sleep(std::time::Duration::from_millis(20));
        end(&mut core, "p", first, RunOutcome::Green)?;
        let second = begin(&mut core, "p", "U-2", "d")?;
        assert_eq!(queued_kind(&core, second), Some(json!(RunKind::Long)));
        Ok(())
    }

    #[test]
    fn a_bisection_check_is_listed_as_running_and_ends() -> R {
        let (_dir, mut core) = open_core("bisect-end")?;
        let run = begin_bisect(&mut core, "p", "d")?;
        assert_eq!(running(&core), [run]);
        let queued = core
            .events_after(0)
            .iter()
            .map(Recorded::event)
            .find(|e| e.kind == kind::RUN_QUEUED);
        let data = queued.and_then(|e| e.data.as_ref()).ok_or("no data")?;
        assert_eq!(
            (data["unit"].as_str(), data["kind"].clone()),
            (Some(""), json!(RunKind::HoldsOtherWork))
        );
        end(&mut core, "p", run, RunOutcome::NoResult)?;
        assert!(running(&core).is_empty());
        Ok(())
    }

    #[test]
    fn a_left_bisection_check_is_swept_and_no_other_mark() -> R {
        let (_dir, mut core) = open_core("bisect-left")?;
        begin_bisect(&mut core, "p", "d")?;
        let revert = begin_revert(&mut core, "p", "U-1", "d")?;
        let merge = begin_merge(&mut core, "p", "U-2", "d")?;
        let rollback = begin_rollback(&mut core, "p", "U-3", "d")?;
        let gate = begin(&mut core, "p", "U-4", "d")?;
        end_left_bisects(&mut core, "p")?;
        assert_eq!(running(&core), [revert, merge, rollback, gate]);
        Ok(())
    }

    #[test]
    fn a_run_names_the_session_of_the_latest_hand_in_of_its_unit() -> R {
        let (_dir, mut core) = open_core("session")?;
        for (project, unit, session) in [
            ("p", "U-1", "1"),
            ("p", "U-1", "2"),
            ("p", "U-2", "3"),
            ("q", "U-1", "4"),
        ] {
            let mut handed = program_event(project, "result_handed_in", None);
            handed.data = Some(json!({"unit": unit, "session": session}));
            core.record(handed)?;
        }
        let gate = begin(&mut core, "p", "U-1", "d")?;
        end(&mut core, "p", gate, RunOutcome::Green)?;
        let merge = begin_merge(&mut core, "p", "U-1", "d")?;
        let never = begin(&mut core, "p", "U-3", "d")?;
        let sessions = |run: RunId| -> Vec<Option<Value>> {
            let events = core.events_after(0).iter().map(Recorded::event);
            let own = events.filter(|e| e.run == Some(run.0.to_string()));
            own.map(|e| e.data.as_ref().and_then(|d| d.get("session").cloned()))
                .collect()
        };
        assert_eq!(sessions(gate), vec![Some(json!("2")); 3]);
        assert_eq!(sessions(merge), vec![Some(json!("2")); 2]);
        assert_eq!(sessions(never), [None, None]);
        Ok(())
    }
}
