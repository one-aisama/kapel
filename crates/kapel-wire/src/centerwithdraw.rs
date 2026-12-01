//! The center withdraws a unit; an item with the owner's view is refused (R-045, R-047, R-044).

use crate::centerapply::{ApplyError, record_decision};
use crate::centercase::Case;
use crate::plan::record_plan_change;
use crate::status::MoveRecordError;
use crate::withdraw::{WithdrawApplyError, apply_withdraw};
use kapel_core::core::Core;
use kapel_journal::State;
use kapel_merge::queue::Queue;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{PlanFile, WithdrawFacts};
use kapel_runs::list::RunList;
use serde_json::json;

/// Withdraws the unit of the case with the center's reason, in one batch; a refusal records nothing.
pub fn apply_center_withdraw(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    reason: &str,
) -> Result<(), ApplyError> {
    let unit = case.unit.as_str();
    let planned = plan.units.iter().find(|u| u.id == unit);
    let item = planned.and_then(|u| plan.items.iter().find(|i| i.id == u.item));
    let Some(item) = item else {
        return Err(ApplyError::Refused(format!("unit {unit} has no item in the plan")));
    };
    if item.view {
        let id = &item.id;
        return Err(ApplyError::Refused(format!(
            "only the owner's word allows withdrawing item {id}: answer with ask and withdraw_item true"
        )));
    }
    core.batch(|core| {
        let status = State::from_events(core.events_after(0)).status(unit);
        let data = json!({"outcome": "withdraw", "reason": reason});
        // Before the move, so a stuck unit still gets its analysis.
        record_decision(core, project, session, case, data)?;
        let facts = WithdrawFacts {
            unit: unit.to_string(),
            status,
            run_ids: Vec::new(),
            in_merge_queue: status == Some(UnitStatus::InMergeQueue),
            branch_open: !matches!(status, None | Some(UnitStatus::InList)),
        };
        let (mut runs, mut queue) = (RunList::default(), Queue::new(""));
        let applied = apply_withdraw(core, project, &mut runs, &mut queue, &facts, Role::Center, reason);
        applied.map_err(|e| match e {
            WithdrawApplyError::Plan(_) | WithdrawApplyError::Move(MoveRecordError::Move(_)) => {
                ApplyError::Refused(format!("{e:?}"))
            }
            _ => ApplyError::Failed(format!("{e:?}")),
        })?;
        let parent = std::slice::from_ref(&item.id);
        let changed = record_plan_change(core, project, "removed", unit, parent, Role::Center);
        changed.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centercase::CaseKind;
    use crate::status::record_move;
    use crate::testdir::TestDir;
    use kapel_plan::{MoveProof, parse_plan};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// The result, the new event kinds and the status after.
    type Ran = (Result<(), ApplyError>, Vec<String>, Option<UnitStatus>);

    /// Withdraws the stuck U-1; gives the result, the new event kinds and the status after.
    fn run(name: &str, view: bool) -> R<Ran> {
        let dir = TestDir::new("centerwithdraw", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::Stuck] {
            record_move(&mut core, "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let text = format!(
            "wave=1\n[[item]]\nid='P'\ntitle='t'\nwave=1\nview={view}\n\
             [[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n"
        );
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let before = core.events_after(0).len();
        let result = apply_center_withdraw(&mut core, "web", "s-1", &plan, &case, "no need");
        let new = core.events_after(0).iter().skip(before);
        let kinds = new.map(|r| r.event().kind.clone()).collect();
        let status = State::from_events(core.events_after(0)).status("U-1");
        Ok((result, kinds, status))
    }

    #[test]
    fn a_stuck_technical_unit_is_dropped_with_its_records() -> R {
        let (result, kinds, status) = run("technical", false)?;
        assert_eq!(result, Ok(()));
        let want = [
            "center_decision",
            "stuck_analysis",
            "branch_closed",
            "unit_withdrawn",
            kapel_journal::state::STATUS_KIND,
            "plan_change",
        ];
        assert_eq!(kinds, want);
        assert_eq!(status, Some(UnitStatus::Dropped));
        Ok(())
    }

    #[test]
    fn a_view_item_is_refused_and_nothing_is_recorded() -> R {
        let (result, kinds, status) = run("view", true)?;
        let told = |reason: &str| reason.contains("owner's word") && reason.contains("withdraw_item true");
        assert!(matches!(result, Err(ApplyError::Refused(r)) if told(&r)));
        assert!(kinds.is_empty());
        assert_eq!(status, Some(UnitStatus::Stuck));
        Ok(())
    }
}
