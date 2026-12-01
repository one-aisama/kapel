//! An executor's task is a given-out unit: in the plan and running (R-015).

use kapel_model::UnitStatus;
use kapel_plan::{PlanFile, Unit};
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
