//! The Attempt page of a unit: its steps, tests, runs and status, from the journal (R-104).

use crate::attemptfold::Attempt;
use kapel_journal::state::State;
use kapel_journal::{Event, KAPEL_WIDE, Recorded};
use kapel_link::{AttemptPage, RunRef};
use serde_json::Value;

/// Follows one run event: a queued run of the unit is added, later events of its number change it.
fn follow(runs: &mut Vec<RunRef>, event: &Event, unit: &str) {
    let state = match event.kind.as_str() {
        "run_queued" | "run_returned" => "queued",
        "run_started" => "running",
        "run_finished" => "finished",
        "run_cancelled" => "cancelled",
        _ => return,
    };
    let field = |key: &str| event.data.as_ref().and_then(|data| data.get(key));
    // A return names its run only in the data.
    let numbered = || Some(field("run")?.as_u64()?.to_string());
    let Some(id) = event.run.clone().or_else(numbered) else {
        return;
    };
    if let Some(run) = runs.iter_mut().find(|run| run.id == id) {
        run.state = state.to_owned();
        run.outcome = event.outcome.map(|outcome| outcome.label().to_owned());
        return;
    }
    // A gate run names its unit only in the data.
    let named = event.unit.as_deref().or_else(|| field("unit").and_then(Value::as_str));
    if event.kind == "run_queued" && named == Some(unit) {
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
        follow(&mut runs, event, unit);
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
