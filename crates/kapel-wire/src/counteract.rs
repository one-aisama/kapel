//! What the unit counter asks after a failure, recorded by the program (R-048, R-059, R-119).

use crate::base::draft_in;
use crate::buildloop::LoopError;
use crate::status::record_move_in;
use crate::unitcounter::{counter_settings, unit_counter};
use kapel_core::core::Core;
use kapel_gate::counter::{CounterAction, StuckReason};
use kapel_model::{Role, UnitStatus};
use kapel_plan::MoveProof;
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
        CounterAction::CutFiner => {
            let cuts = found.counter.cuts;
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
                record(core, CUT_DUE, data)?;
            }
        }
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
