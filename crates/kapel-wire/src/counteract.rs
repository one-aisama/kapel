//! What the unit counter asks after a failure, recorded by the program (R-048, R-059, R-119).

use crate::base::draft_in;
use crate::buildloop::LoopError;
use crate::inbox::{record_item, waiting_from_events};
use crate::status::record_move_in;
use crate::unitcounter::{counter_settings, unit_counter};
use kapel_core::core::{Core, CoreError};
use kapel_gate::counter::{CounterAction, StuckReason};
use kapel_journal::State;
use kapel_model::{Role, UnitStatus};
use kapel_plan::MoveProof;
use kapel_word::{InboxItem, InboxKind};
use serde_json::{Value, json};

const CUT_DUE: &str = "cut_finer_due";

/// Reads the counter of a unit that did not reach the merge queue and carries its action out: a due cut is recorded
/// once for each count of cuts, a stuck unit moves to Stuck with the reason. The caller batches the step (R-099).
pub(crate) fn counteract(core: &mut Core, project: &str, unit: &str) -> Result<(), LoopError> {
    let found = unit_counter(core.events_after(0), project, unit)?;
    let record = |core: &mut Core, kind: &str, data: Value| {
        let event = draft_in(project, kind, Role::Program, Some(unit), data);
        core.record(event).map(drop)
    };
    match found.action {
        CounterAction::Continue => {}
        CounterAction::CutFiner => record_cut_due(core, project, unit, found.counter.cuts)?,
        CounterAction::Stuck { reason, .. } => {
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            record_move_in(core, project, unit, UnitStatus::Stuck, Role::Program, &proof)?;
            let reason = match reason {
                StuckReason::TwoCutsFailed => "two_cuts_failed",
                StuckReason::NoMovement => "no_movement",
            };
            record(core, "unit_stuck", json!({"reason": reason}))?;
            // At the cut limit the center cannot cut again, so the owner is told.
            if found.counter.cuts >= counter_settings(core.events_after(0), project)?.cuts_before_stuck {
                let failures = found.counter.failures;
                let title = format!("Unit {unit} is held after {failures} failed attempts");
                hold(core, project, unit, reason, failures, &title)?;
            }
        }
    }
    Ok(())
}

/// Records that a finer cut is due, once for each count of cuts.
fn record_cut_due(core: &mut Core, project: &str, unit: &str, cuts: u32) -> Result<(), LoopError> {
    let recorded = core.events_after(0).iter().map(|r| r.event()).any(|e| {
        e.kind == CUT_DUE
            && e.project == project
            && e.unit.as_deref() == Some(unit)
            && e.data.as_ref().is_some_and(|d| d["cuts"] == cuts)
    });
    if !recorded {
        // The cut falls due when the failures reach the threshold; the counter then starts afresh.
        let threshold = counter_settings(core.events_after(0), project)?.threshold;
        let data = json!({"unit": unit, "failures": threshold, "threshold": threshold, "cuts": cuts});
        core.record(draft_in(project, CUT_DUE, Role::Program, Some(unit), data))?;
    }
    Ok(())
}

const CUT_REFUSED: &str = "cut_refused";

/// Holds a unit at its limit whose cut the center cannot get accepted, moving it to Stuck first. A unit whose status
/// has no move to Stuck is left as it is. The caller batches the step (R-048, R-099).
pub(crate) fn hold_refused_cut(core: &mut Core, project: &str, unit: &str) -> Result<(), LoopError> {
    if unit_counter(core.events_after(0), project, unit)?.action == CounterAction::Continue {
        return Ok(());
    }
    match State::from_events(core.events_after(0)).status_in(project, unit) {
        Some(UnitStatus::Stuck) => {}
        Some(UnitStatus::Running | UnitStatus::AtGate) => {
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            record_move_in(core, project, unit, UnitStatus::Stuck, Role::Program, &proof)?;
        }
        _ => return Ok(()),
    }
    hold_at_limit(core, project, unit, CUT_REFUSED)
}

/// Holds a unit whose run without a result or refused cut left it at its limit. The caller has moved the unit to Stuck and batches the step (R-048, R-099).
pub(crate) fn hold_at_limit(core: &mut Core, project: &str, unit: &str, reason: &str) -> Result<(), LoopError> {
    let found = unit_counter(core.events_after(0), project, unit)?;
    let failures = match found.action {
        CounterAction::Continue => return Ok(()),
        CounterAction::CutFiner => {
            record_cut_due(core, project, unit, found.counter.cuts)?;
            counter_settings(core.events_after(0), project)?.threshold
        }
        CounterAction::Stuck { .. } => found.counter.failures,
    };
    let what = match reason {
        CUT_REFUSED => "failed attempts",
        _ => "runs without a result",
    };
    let title = format!("Unit {unit} is held after {failures} {what}");
    hold(core, project, unit, reason, failures, &title)
}

/// Records the hold of a unit and tells the owner, unless an item of a hold of this unit still waits.
fn hold(core: &mut Core, project: &str, unit: &str, reason: &str, failures: u32, title: &str) -> Result<(), LoopError> {
    let data = json!({"reason": reason, "failures": failures});
    core.record(draft_in(project, "unit_held", Role::Program, Some(unit), data))?;
    let events = core.events_after(0);
    // The id alone does not tell the unit: one unit's id may extend another's.
    let waits = waiting_from_events(events)
        .iter()
        .any(|i| i.id.starts_with("held-") && i.project == project && i.waits_unit.as_deref() == Some(unit));
    if waits {
        return Ok(());
    }
    let id = format!("held-{project}-{unit}-{}", events.len());
    let mut item = InboxItem::new(&id, project, InboxKind::CenterQuestion, title, unit)
        .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
    item.waits_unit = Some(unit.to_string());
    item.options = ["cut it finer", "defer it", "answer and run it again"]
        .map(String::from)
        .to_vec();
    record_item(core, &item)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    #[test]
    fn at_the_cut_limit_a_unit_with_a_red_gate_is_held_with_one_item() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("counteract", "cut-limit")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (from, to) in [("U", "U-0"), ("U-0", "U-1")] {
            let data = json!({"outcome": "cut", "ids": [to]});
            core.record(draft_in("p", "center_decision", Role::Center, Some(from), data))?;
        }
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        // The second round finds the unit stuck again while the first item still waits.
        for (round, attempts) in [(1, 3), (2, 1)] {
            for to in [UnitStatus::InList, UnitStatus::Running] {
                record_move_in(&mut core, "p", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            for _ in 0..attempts {
                let red = json!({"outcome": "red", "failed_steps": ["test"]});
                core.record(draft_in("p", "run_finished", Role::Program, Some("U-1"), json!({})))?;
                core.record(draft_in("p", "gate_result", Role::Program, Some("U-1"), red))?;
            }
            counteract(&mut core, "p", "U-1").map_err(|e| format!("{e:?}"))?;
            let events = core.events_after(0);
            let status = State::from_events(events).status_in("p", "U-1");
            assert_eq!(status, Some(UnitStatus::Stuck));
            let held = events.iter().filter(|r| r.event().kind == "unit_held");
            assert_eq!(held.count(), round);
            let waiting = waiting_from_events(events);
            let [item] = waiting.as_slice() else {
                return Err(format!("not one item: {waiting:?}").into());
            };
            assert!(item.id.starts_with("held-p-U-1-"));
            assert_eq!(item.waits_unit.as_deref(), Some("U-1"));
            let title = events.iter().filter_map(|r| r.event().data.as_ref());
            let title: Vec<_> = title.filter_map(|d| d["title"].as_str()).collect();
            assert_eq!(title, ["Unit U-1 is held after 3 failed attempts"]);
        }
        Ok(())
    }
}
