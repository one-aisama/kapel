//! Plan for withdrawing a unit: what to cancel, leave and close (R-047, R-044).
use crate::moves::{MoveError, MoveProof, check_move};
use kapel_model::{Role, UnitStatus};

/// What the program knows about the unit to withdraw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithdrawFacts {
    pub unit: String,
    pub status: Option<UnitStatus>,
    pub run_ids: Vec<String>,
    pub in_merge_queue: bool,
    pub branch_open: bool,
}

/// The steps that withdraw the unit, with the record to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WithdrawPlan {
    pub unit: String,
    pub cancel_runs: Vec<String>,
    pub leave_queue: bool,
    pub close_branch: bool,
    pub new_status: UnitStatus,
    pub record: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WithdrawError {
    ReasonRequired,
    Move(MoveError),
}

/// Plans a withdrawal: the move to Dropped must be legal and the reason given.
pub fn plan_withdraw(facts: &WithdrawFacts, who: Role, reason: &str) -> Result<WithdrawPlan, WithdrawError> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(WithdrawError::ReasonRequired);
    }
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    check_move(facts.status, UnitStatus::Dropped, who, &proof).map_err(WithdrawError::Move)?;
    Ok(WithdrawPlan {
        unit: facts.unit.clone(),
        cancel_runs: facts.run_ids.clone(),
        leave_queue: facts.in_merge_queue,
        close_branch: facts.branch_open,
        new_status: UnitStatus::Dropped,
        record: format!("{} withdrawn: {reason}", facts.unit),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(status: UnitStatus, runs: &[&str], queue: bool, branch: bool) -> WithdrawFacts {
        WithdrawFacts {
            unit: "U-9".to_string(),
            status: Some(status),
            run_ids: runs.iter().map(|r| r.to_string()).collect(),
            in_merge_queue: queue,
            branch_open: branch,
        }
    }

    #[test]
    fn queued_unit_with_runs_is_fully_withdrawn() {
        let f = facts(UnitStatus::InMergeQueue, &["r1", "r2"], true, true);
        let plan = plan_withdraw(&f, Role::Center, "not needed").unwrap();
        assert_eq!(plan.cancel_runs, vec!["r1", "r2"]);
        assert!(plan.leave_queue && plan.close_branch);
        assert_eq!(plan.new_status, UnitStatus::Dropped);
        assert!(plan.record.contains("U-9") && plan.record.contains("not needed"));
    }

    #[test]
    fn listed_unit_without_runs_has_nothing_to_cancel() {
        let f = facts(UnitStatus::InList, &[], false, false);
        let plan = plan_withdraw(&f, Role::Owner, "dup").unwrap();
        assert!(plan.cancel_runs.is_empty());
        assert!(!plan.leave_queue && !plan.close_branch);
    }

    #[test]
    fn blank_reason_is_refused() {
        let f = facts(UnitStatus::InList, &[], false, false);
        assert_eq!(
            plan_withdraw(&f, Role::Center, "  "),
            Err(WithdrawError::ReasonRequired)
        );
    }

    #[test]
    fn dropped_unit_is_refused() {
        let f = facts(UnitStatus::Dropped, &[], false, false);
        assert!(matches!(
            plan_withdraw(&f, Role::Center, "again"),
            Err(WithdrawError::Move(MoveError::IllegalMove { .. }))
        ));
    }

    #[test]
    fn unit_at_gate_with_runs_and_branch_gets_a_plan_to_dropped() {
        let f = facts(UnitStatus::AtGate, &["r1"], false, true);
        let plan = plan_withdraw(&f, Role::Center, "late").unwrap();
        assert_eq!(plan.cancel_runs, vec!["r1"]);
        assert!(plan.close_branch && !plan.leave_queue);
        assert_eq!(plan.new_status, UnitStatus::Dropped);
    }
}
