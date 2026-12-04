//! The Attempt page of a unit: its steps, tests, runs and status, from the journal (R-104).

use crate::attemptfold::Attempt;
use kapel_journal::state::State;
use kapel_journal::{Event, KAPEL_WIDE, Recorded};
use kapel_link::{AttemptPage, RunRef};
use serde_json::Value;

/// The number of the run an event is about: in the envelope, or for a return only in the data.
pub(crate) fn run_id(event: &Event) -> Option<String> {
    let numbered = || Some(event.data.as_ref()?.get("run")?.as_u64()?.to_string());
    event.run.clone().or_else(numbered)
}

/// The unit a run event names: a gate run names it only in the data.
pub(crate) fn named(event: &Event) -> Option<&str> {
    let data = || event.data.as_ref()?.get("unit").and_then(Value::as_str);
    event.unit.as_deref().or_else(data)
}

/// Follows one run event: a queued run of `unit` is added, later events of its number change it.
pub(crate) fn follow(runs: &mut Vec<RunRef>, event: &Event, unit: Option<&str>) {
    let state = match event.kind.as_str() {
        "run_queued" | "run_returned" => "queued",
        "run_started" => "running",
        "run_finished" => "finished",
        "run_cancelled" => "cancelled",
        _ => return,
    };
    let Some(id) = run_id(event) else {
        return;
    };
    if let Some(run) = runs.iter_mut().find(|run| run.id == id) {
        run.state = state.to_owned();
        run.outcome = event.outcome.map(|outcome| outcome.label().to_owned());
        return;
    }
    if event.kind == "run_queued" && named(event) == unit {
        runs.push(RunRef {
            id,
            state: state.to_owned(),
            outcome: None,
        });
    }
}

/// The page of `unit`; the reason when no event of the project names it.
pub fn page(events: &[Recorded], project: &str, unit: &str) -> Result<AttemptPage, String> {
    let (mut attempt, mut runs, mut known) = (Attempt::default(), Vec::new(), false);
    for event in events.iter().map(Recorded::event) {
        if event.project != project && event.project != KAPEL_WIDE {
            continue;
        }
        follow(&mut runs, event, Some(unit));
        if event.project == project && event.unit.as_deref() == Some(unit) {
            known = true;
            attempt.apply(event);
        }
    }
    if !known {
        return Err(format!("no unit {unit}"));
    }
    let status = State::from_events(events).status_in(project, unit);
    Ok(AttemptPage {
        unit: unit.to_owned(),
        attempt: attempt.number,
        status: status.map(|status| status.label().to_owned()),
        steps: attempt.steps(status),
        runs,
        tests: attempt.tests,
    })
}
