//! What the unit counter asks after a failure, recorded by the program (R-048, R-059, R-119).

use crate::base::draft_in;
use crate::buildloop::LoopError;
use crate::inbox::{record_item, waiting_from_events};
use crate::status::record_move_in;
use crate::unitcounter::{counter_settings, unit_counter};
use kapel_core::core::{Core, CoreError};
use kapel_gate::counter::{CounterAction, StuckReason};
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

/// Holds a unit whose run without a result left it at its limit: records the hold and tells the owner, unless an item
/// of this hold still waits. The caller has moved the unit to Stuck and batches the step (R-048, R-099).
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
    let title = format!("Unit {unit} is held after {failures} runs without a result");
    let mut item = InboxItem::new(&id, project, InboxKind::CenterQuestion, &title, unit)
        .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
    item.waits_unit = Some(unit.to_string());
    item.options = ["cut it finer", "defer it", "answer and run it again"]
        .map(String::from)
        .to_vec();
    record_item(core, &item)?;
    Ok(())
}
