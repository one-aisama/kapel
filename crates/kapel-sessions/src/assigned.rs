//! An executor's task is a given-out unit, in the plan and running; the hand-in of its result is checked (R-015).

use crate::record::SessionRecord;
use crate::stream::{NewEvent, new_event};
use kapel_model::UnitStatus;
use kapel_plan::{PlanFile, Unit};
use serde_json::json;
use std::collections::HashMap;

/// Why a unit cannot be an executor's task.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum TaskRefusal {
    #[error("unit {unit} is not in the plan")]
    NotInPlan { unit: String },
    #[error("unit {unit} is not given out: its status is {}", .status.label())]
    NotGivenOut { unit: String, status: UnitStatus },
}

/// The unit as an executor's task: it is in the plan and running; no status entry means in list.
pub fn given_out<'a>(
    plan: &'a PlanFile,
    statuses: &HashMap<String, UnitStatus>,
    unit_id: &str,
) -> Result<&'a Unit, TaskRefusal> {
    let unit = plan.units.iter().find(|u| u.id == unit_id);
    let unit = unit.ok_or_else(|| TaskRefusal::NotInPlan { unit: unit_id.into() })?;
    match statuses.get(unit_id).copied().unwrap_or(UnitStatus::InList) {
        UnitStatus::Running => Ok(unit),
        status => Err(TaskRefusal::NotGivenOut {
            unit: unit_id.into(),
            status,
        }),
    }
}

/// Why a handed-in result is not accepted.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum HandInRefusal {
    #[error("the session was given unit {assigned}, not {claimed}")]
    OtherUnit { assigned: String, claimed: String },
    #[error(transparent)]
    Task(#[from] TaskRefusal),
    #[error("the commit is blank")]
    BlankCommit,
}

/// The answer to a hand-in and the journal event that records it.
#[derive(Debug, Clone, PartialEq)]
pub struct HandIn {
    pub accepted: Result<(), HandInRefusal>,
    pub event: NewEvent,
}

/// An executor hands in a commit as the result of the claimed unit.
pub fn hand_in(
    rec: &SessionRecord,
    project: &str,
    assigned_unit: &str,
    claimed_unit: &str,
    commit: &str,
    plan: &PlanFile,
    statuses: &HashMap<String, UnitStatus>,
) -> HandIn {
    let accepted = check(assigned_unit, claimed_unit, commit, plan, statuses);
    let (kind, data) = match &accepted {
        Ok(()) => ("result_handed_in", json!({"unit": claimed_unit, "commit": commit})),
        Err(refusal) => (
            "result_refused",
            json!({"unit": claimed_unit, "reason": refusal.to_string()}),
        ),
    };
    HandIn {
        accepted,
        event: new_event(rec, project, kind, data),
    }
}

fn check(
    assigned: &str,
    claimed: &str,
    commit: &str,
    plan: &PlanFile,
    statuses: &HashMap<String, UnitStatus>,
) -> Result<(), HandInRefusal> {
    if assigned != claimed {
        return Err(HandInRefusal::OtherUnit {
            assigned: assigned.into(),
            claimed: claimed.into(),
        });
    }
    given_out(plan, statuses, claimed)?;
    if commit.trim().is_empty() {
        return Err(HandInRefusal::BlankCommit);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::tests::rec;
    use kapel_plan::{PlanError, parse_plan};

    const PLAN: &str = r#"
wave = 1
unit = [
  { id = "U-001", item = "P-001", title = "One", files = [], size = 10, what = "one" },
]
"#;

    fn one(status: UnitStatus) -> HashMap<String, UnitStatus> {
        HashMap::from([("U-001".to_string(), status)])
    }

    #[test]
    fn unit_not_in_plan() -> Result<(), PlanError> {
        let plan = parse_plan(PLAN)?;
        let unit = "U-009".to_string();
        let statuses = HashMap::from([(unit.clone(), UnitStatus::Running)]);
        assert_eq!(given_out(&plan, &statuses, &unit), Err(TaskRefusal::NotInPlan { unit }));
        Ok(())
    }

    #[test]
    fn every_other_status_is_refused() -> Result<(), PlanError> {
        use UnitStatus as S;
        let plan = parse_plan(PLAN)?;
        for status in [
            S::InList,
            S::WaitsSlot,
            S::WaitsAnswer,
            S::AtGate,
            S::InMergeQueue,
            S::Merged,
            S::RolledBack,
            S::Done,
            S::Stuck,
            S::Dropped,
        ] {
            let unit = "U-001".to_string();
            assert_eq!(
                given_out(&plan, &one(status), &unit),
                Err(TaskRefusal::NotGivenOut { unit, status })
            );
        }
        Ok(())
    }

    #[test]
    fn no_status_entry_counts_as_in_list() -> Result<(), PlanError> {
        let plan = parse_plan(PLAN)?;
        let refusal = TaskRefusal::NotGivenOut {
            unit: "U-001".into(),
            status: UnitStatus::InList,
        };
        assert_eq!(given_out(&plan, &HashMap::new(), "U-001"), Err(refusal));
        Ok(())
    }

    #[test]
    fn running_unit_is_returned() -> Result<(), PlanError> {
        let plan = parse_plan(PLAN)?;
        let got = given_out(&plan, &one(UnitStatus::Running), "U-001");
        assert_eq!(got.map(|u| u.title.as_str()), Ok("One"));
        Ok(())
    }

    fn assert_refused(got: HandIn, unit: &str, refusal: HandInRefusal) {
        assert_eq!(got.event.kind, "result_refused");
        assert_eq!(got.event.data["unit"], unit);
        assert_eq!(got.event.data["reason"], refusal.to_string());
        assert_eq!(got.accepted, Err(refusal));
    }

    #[test]
    fn other_unit_is_refused() -> Result<(), PlanError> {
        let plan = parse_plan(PLAN)?;
        let statuses = one(UnitStatus::Running);
        let got = hand_in(&rec(), "p", "U-002", "U-001", "abc", &plan, &statuses);
        let refusal = HandInRefusal::OtherUnit {
            assigned: "U-002".into(),
            claimed: "U-001".into(),
        };
        assert_refused(got, "U-001", refusal);
        Ok(())
    }

    #[test]
    fn blank_commit_is_refused() -> Result<(), PlanError> {
        let plan = parse_plan(PLAN)?;
        let statuses = one(UnitStatus::Running);
        let got = hand_in(&rec(), "p", "U-001", "U-001", " \t", &plan, &statuses);
        assert_refused(got, "U-001", HandInRefusal::BlankCommit);
        Ok(())
    }

    #[test]
    fn unit_not_running_is_refused() -> Result<(), PlanError> {
        let plan = parse_plan(PLAN)?;
        let statuses = one(UnitStatus::AtGate);
        let got = hand_in(&rec(), "p", "U-001", "U-001", "abc", &plan, &statuses);
        let refusal = TaskRefusal::NotGivenOut {
            unit: "U-001".into(),
            status: UnitStatus::AtGate,
        };
        assert_refused(got, "U-001", refusal.into());
        Ok(())
    }

    #[test]
    fn accepted_result_is_recorded() -> Result<(), PlanError> {
        let plan = parse_plan(PLAN)?;
        let statuses = one(UnitStatus::Running);
        let got = hand_in(&rec(), "p", "U-001", "U-001", "abc", &plan, &statuses);
        assert_eq!(got.accepted, Ok(()));
        assert_eq!(got.event.kind, "result_handed_in");
        assert_eq!(got.event.project, "p");
        assert_eq!(got.event.who.session.as_deref(), Some("S-1"));
        let data = json!({"unit": "U-001", "commit": "abc", "session": "S-1", "device": "dev-a"});
        assert_eq!(got.event.data, data);
        Ok(())
    }
}
