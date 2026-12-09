//! What the unit counter asks after a failure, recorded by the program (R-048, R-059, R-119).

use crate::base::draft_in;
use crate::buildloop::LoopError;
use crate::status::record_move_in;
use crate::unitcounter::{counter_settings, unit_counter};
use kapel_core::core::Core;
use kapel_gate::counter::{CounterAction, StuckReason};
use kapel_journal::State;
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
            // At the cut limit the center cannot cut again: the hold is recorded, the case stays open for the center.
            if found.counter.cuts >= counter_settings(core.events_after(0), project)?.cuts_before_stuck {
                hold(core, project, unit, reason, found.counter.failures)?;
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
    hold(core, project, unit, reason, failures)
}

/// Records the hold of a unit. No item goes to the owner: the center gets the stuck case, and the owner hears when
/// the center gives it up three times (R-014).
fn hold(core: &mut Core, project: &str, unit: &str, reason: &str, failures: u32) -> Result<(), LoopError> {
    let data = json!({"reason": reason, "failures": failures});
    core.record(draft_in(project, "unit_held", Role::Program, Some(unit), data))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centercase::{CaseKind, exhausted_cases, open_cases};
    use crate::centerheld::record_exhausted_items;
    use crate::inbox::waiting_from_events;
    use crate::testdir::TestDir;
    use kapel_plan::{PlanFile, parse_plan};

    fn plan() -> Result<PlanFile, String> {
        let unit = "[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=['a.rs']\nsize=1\nwhat='w'\n";
        parse_plan(&format!("wave=1\n{unit}")).map_err(|e| format!("{e:?}"))
    }

    #[test]
    fn at_the_cut_limit_a_unit_with_a_red_gate_is_held_without_an_item() -> Result<(), Box<dyn std::error::Error>> {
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
            let added = events.iter().filter(|r| r.event().kind == "inbox_item_added");
            assert_eq!(added.count(), 0);
            let cases = open_cases(events, "p", &plan()?);
            let [case] = cases.as_slice() else {
                return Err(format!("not one case: {cases:?}").into());
            };
            assert_eq!((case.unit.as_str(), case.kind), ("U-1", CaseKind::Stuck));
        }
        Ok(())
    }

    #[test]
    fn a_held_unit_tells_the_owner_only_after_three_give_ups() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("counteract", "give-ups")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        record_move_in(&mut core, "p", "U-1", UnitStatus::Stuck, Role::Program, &proof)
            .map_err(|e| format!("{e:?}"))?;
        hold(&mut core, "p", "U-1", "two_cuts_failed", 3).map_err(|e| format!("{e:?}"))?;
        let plan = plan()?;
        for given_up in 0..3 {
            assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 0, "{given_up}");
            let [case] = open_cases(core.events_after(0), "p", &plan)
                .try_into()
                .map_err(|_| "no case")?;
            let mut event = draft_in("p", "center_gave_up", Role::Program, Some("U-1"), json!({}));
            event.cause = Some(case.seq);
            core.record(event)?;
        }
        assert!(open_cases(core.events_after(0), "p", &plan).is_empty());
        assert_eq!(exhausted_cases(core.events_after(0), "p", &plan).len(), 1);
        assert_eq!(record_exhausted_items(&mut core, "p", &plan)?, 1);
        // The owner's answer releases the unit: the item carries the unit to release.
        let seq = exhausted_cases(core.events_after(0), "p", &plan)[0].seq;
        let items = waiting_from_events(core.events_after(0));
        let [item] = items.as_slice() else {
            return Err(format!("not one item: {items:?}").into());
        };
        assert_eq!(item.id, format!("held-p-{seq}-given-up"));
        assert_eq!(item.waits_unit.as_deref(), Some("U-1"));
        let data = json!({"item_id": item.id, "unit_to_release": item.waits_unit});
        core.record(draft_in("p", "inbox_item_answered", Role::Program, None, data))?;
        let cases = open_cases(core.events_after(0), "p", &plan);
        assert_eq!(cases.iter().map(|c| c.kind).collect::<Vec<_>>(), [CaseKind::Answered]);
        Ok(())
    }
}
