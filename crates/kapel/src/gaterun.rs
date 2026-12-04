//! The unit gate of a handed-in commit as an entry of the common run list (R-065).

use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded};
use kapel_metrics::kind;
use kapel_model::RunOutcome;
use kapel_runs::run::{RunId, RunKind};
use kapel_wire::runevents::next_run_id;
use serde_json::{Value, json};

use crate::recover::program_event;

/// The mark in the data of the run events that tells a gate run.
const MARK: &str = "gate";

/// A run event of a gate. It has no unit in the envelope: the open run of a unit is its line.
fn event(project: &str, kind: &str, run: RunId, data: Value) -> Event {
    Event {
        run: Some(run.0.to_string()),
        data: Some(data),
        ..program_event(project, kind, None)
    }
}

/// Records that the gate of `unit` is queued and started on `device`, under a fresh run number.
pub fn begin(core: &mut Core, project: &str, unit: &str, device: &str) -> Result<RunId, CoreError> {
    core.batch(|core| {
        let run = next_run_id(core.events_after(0));
        let data = json!({"kind": RunKind::Short, "unit": unit, MARK: true});
        core.record(event(project, kind::RUN_QUEUED, run, data.clone()))?;
        let mut started = event(project, kind::RUN_STARTED, run, data);
        started.device = Some(device.to_owned());
        core.record(started)?;
        Ok(run)
    })
}

/// Records that the gate run finished with `outcome`.
pub fn end(core: &mut Core, project: &str, run: RunId, outcome: RunOutcome) -> Result<(), CoreError> {
    let mut finished = event(project, kind::RUN_FINISHED, run, json!({MARK: true}));
    let own = core.events_after(0).iter().rev().map(Recorded::event);
    let mut own = own.filter(|e| e.kind == kind::RUN_STARTED && e.run == finished.run);
    finished.device = own.find_map(|e| e.device.clone());
    finished.outcome = Some(outcome);
    core.record(finished).map(drop)
}

/// Ends with no result every gate run of the project that is still open: its gate died with the previous process.
pub fn end_left(core: &mut Core, project: &str) -> Result<(), CoreError> {
    let own = core.events_after(0).iter().map(Recorded::event);
    let own: Vec<&Event> = own.filter(|e| e.project == project).collect();
    let gate = |e: &&&Event| e.kind == kind::RUN_QUEUED && e.data.as_ref().is_some_and(|d| d[MARK] == true);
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
