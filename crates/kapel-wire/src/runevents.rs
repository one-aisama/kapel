//! Run, merge and code map events that the metrics read (R-091).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded};
use kapel_metrics::kind;
use kapel_model::{Role, RunOutcome};
use kapel_runs::run::{Requirements, RunId, RunKind};
use serde_json::{Value, json};

/// A program event of `project` with empty data.
fn event(kind: &str, project: &str, unit: Option<&str>) -> Event {
    draft_in(project, kind, Role::Program, unit, json!({}))
}

/// Like `event`, with the run number as decimal text in the envelope.
fn run_event(kind: &str, project: &str, run: RunId, unit: &str) -> Event {
    Event {
        run: Some(run.0.to_string()),
        ..event(kind, project, Some(unit))
    }
}

fn record(core: &mut Core, event: Event) -> Result<(), CoreError> {
    core.record(event).map(|_| ())
}

/// Records that a run of the unit was put in the queue.
pub fn record_run_queued(core: &mut Core, project: &str, run: RunId, unit: &str) -> Result<(), CoreError> {
    record(core, run_event(kind::RUN_QUEUED, project, run, unit))
}

/// Records that a run of the unit was put in the queue with its kind and requirements (R-065).
pub fn record_run_queued_with(
    core: &mut Core,
    project: &str,
    run: RunId,
    unit: &str,
    run_kind: RunKind,
    needs: &Requirements,
) -> Result<(), CoreError> {
    let event = Event {
        data: Some(json!({"kind": run_kind, "needs": needs})),
        ..run_event(kind::RUN_QUEUED, project, run, unit)
    };
    record(core, event)
}

/// Records that a run of the unit was refused for `reason` and is not queued (R-069).
pub fn record_run_refused(
    core: &mut Core,
    project: &str,
    run: RunId,
    unit: &str,
    reason: &str,
) -> Result<(), CoreError> {
    let event = Event {
        data: Some(json!({"reason": reason})),
        ..run_event("run_refused", project, run, unit)
    };
    record(core, event)
}

/// Records that a run started on `device`.
pub fn record_run_started(
    core: &mut Core,
    project: &str,
    run: RunId,
    unit: &str,
    device: &str,
) -> Result<(), CoreError> {
    let event = Event {
        device: Some(device.to_string()),
        ..run_event(kind::RUN_STARTED, project, run, unit)
    };
    record(core, event)
}

/// Records that a run finished with `outcome`; the device is set when known.
pub fn record_run_finished(
    core: &mut Core,
    project: &str,
    run: RunId,
    unit: &str,
    device: Option<&str>,
    outcome: RunOutcome,
) -> Result<(), CoreError> {
    let event = Event {
        device: device.map(str::to_string),
        outcome: Some(outcome),
        ..run_event(kind::RUN_FINISHED, project, run, unit)
    };
    record(core, event)
}

/// The device of a full run that runs where Kapel runs.
const FULL_RUN_DEVICE: &str = "local";

/// [`record_full_run_started_on`] for a full run where Kapel runs.
pub fn record_full_run_started(
    core: &mut Core,
    project: &str,
    run: RunId,
    snapshot: u64,
    run_kind: RunKind,
) -> Result<(), CoreError> {
    record_full_run_started_on(core, project, run, snapshot, run_kind, FULL_RUN_DEVICE)
}

/// Records that the full run of snapshot `snapshot` was queued and started on `device`; it belongs to
/// no unit (R-078).
pub fn record_full_run_started_on(
    core: &mut Core,
    project: &str,
    run: RunId,
    snapshot: u64,
    run_kind: RunKind,
    device: &str,
) -> Result<(), CoreError> {
    let run = Some(run.0.to_string());
    let queued = Event {
        run: run.clone(),
        data: Some(json!({"snapshot": snapshot, "kind": run_kind})),
        ..event(kind::RUN_QUEUED, project, None)
    };
    record(core, queued)?;
    let started = Event {
        run,
        device: Some(device.to_owned()),
        ..event(kind::RUN_STARTED, project, None)
    };
    record(core, started)
}

/// Records that a full run finished with `outcome`, on the device its start names.
pub fn record_full_run_finished(
    core: &mut Core,
    project: &str,
    run: RunId,
    outcome: RunOutcome,
) -> Result<(), CoreError> {
    let run = Some(run.0.to_string());
    let mut events = core.events_after(0).iter().rev().map(Recorded::event);
    let started = events.find(|e| e.kind == kind::RUN_STARTED && e.project == project && e.run == run);
    let device = started.and_then(|e| e.device.clone());
    let finished = Event {
        run,
        device: device.or_else(|| Some(FULL_RUN_DEVICE.to_owned())),
        outcome: Some(outcome),
        ..event(kind::RUN_FINISHED, project, None)
    };
    record(core, finished)
}

/// How long the last finished full run of the project took, by the journal times of its start and finish.
/// Only full runs have no unit.
pub fn last_full_run_ms(events: &[Recorded], project: &str) -> Option<u64> {
    let mut own = events.iter().rev().filter(|r| {
        let e = r.event();
        e.project == project && e.unit.is_none() && e.run.is_some()
    });
    let finished = own.find(|r| r.event().kind == kind::RUN_FINISHED)?;
    let started = own.find(|r| r.event().kind == kind::RUN_STARTED && r.event().run == finished.event().run)?;
    Some(finished.at_ms().saturating_sub(started.at_ms()))
}

/// Records that the merge of the unit finished.
pub fn record_merge_finished(core: &mut Core, project: &str, unit: &str) -> Result<(), CoreError> {
    record(core, event(kind::MERGE_FINISHED, project, Some(unit)))
}

/// Records that the code map of the project was built.
pub fn record_codemap_built(core: &mut Core, project: &str) -> Result<(), CoreError> {
    record(core, event(kind::CODEMAP_BUILT, project, None))
}

/// One above the largest run number in the journal: envelope runs that are numbers, and `data.run` of cancelled
/// and returned runs. `RunId(1)` when there is none; saturates at the maximum.
pub fn next_run_id(events: &[Recorded]) -> RunId {
    let largest = events
        .iter()
        .map(Recorded::event)
        .flat_map(|e| {
            let envelope = e.run.as_deref().and_then(|run| run.parse::<u64>().ok());
            let in_data = matches!(e.kind.as_str(), "run_cancelled" | kind::RUN_RETURNED)
                .then(|| e.data.as_ref()?.get("run").and_then(Value::as_u64))
                .flatten();
            [envelope, in_data]
        })
        .flatten()
        .max();
    RunId(largest.unwrap_or(0).saturating_add(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn setup(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("runevents", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn run_events_are_read_by_the_metrics() -> R {
        let (_dir, mut core) = setup("run")?;
        record_run_queued(&mut core, "p", RunId(7), "U-1")?;
        record_run_started(&mut core, "p", RunId(7), "U-1", "a")?;
        record_run_finished(&mut core, "p", RunId(7), "U-1", Some("a"), RunOutcome::Green)?;
        let events = core.events_after(0);
        let times = kapel_metrics::run_times(events);
        assert_eq!(times.len(), 1);
        assert!(
            times
                .iter()
                .all(|t| t.run == "7" && t.started_ms.is_some() && t.finished_ms.is_some())
        );
        let spans = kapel_metrics::run_spans(events);
        assert_eq!(spans.len(), 1);
        assert!(spans.iter().all(|s| s.device == "a" && s.finished_ms.is_some()));
        assert_eq!(kapel_metrics::finished_runs(events), ["p"]);
        let last = events.last().map(Recorded::event).ok_or("no event")?;
        assert_eq!((last.who.role, last.unit.as_deref()), (Role::Program, Some("U-1")));
        assert_eq!((last.outcome, &last.data), (Some(RunOutcome::Green), &Some(json!({}))));
        Ok(())
    }

    #[test]
    fn merges_and_builds_are_read_by_the_code_map_metric() -> R {
        let (_dir, mut core) = setup("codemap")?;
        record_merge_finished(&mut core, "p", "U-1")?;
        record_codemap_built(&mut core, "p")?;
        record_merge_finished(&mut core, "p", "U-2")?;
        let times = kapel_metrics::codemap_times(core.events_after(0), "p");
        assert_eq!((times.built_ms.len(), times.merged_ms.len()), (1, 2));
        let last = core.events_after(0).last().map(Recorded::event).ok_or("no event")?;
        assert_eq!((last.unit.as_deref(), &last.data), (Some("U-2"), &Some(json!({}))));
        Ok(())
    }

    #[test]
    fn next_run_id_continues_after_a_reopen() -> R {
        let (dir, mut core) = setup("next")?;
        assert_eq!(next_run_id(core.events_after(0)), RunId(1));
        record_run_queued(&mut core, "p", RunId(4), "U-1")?;
        drop(core);
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        assert_eq!(next_run_id(core.events_after(0)), RunId(5));
        for (kind, run) in [("run_cancelled", 8), (kind::RUN_RETURNED, 11), ("other", 20)] {
            core.record(draft_in("kapel", kind, Role::Program, None, json!({"run": run})))?;
        }
        assert_eq!(next_run_id(core.events_after(0)), RunId(12));
        record_run_queued(&mut core, "p", RunId(u64::MAX), "U-1")?;
        assert_eq!(next_run_id(core.events_after(0)), RunId(u64::MAX));
        Ok(())
    }
}
