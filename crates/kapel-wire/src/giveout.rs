//! Give-out of the next unit: usage threshold, give-out check, then the unit runs (R-091, R-039, R-016).

use crate::status::{MoveRecordError, record_move_in};
use crate::usageguard::{check_usage, give_out};
use kapel_core::core::{Core, CoreError};
use kapel_metrics::settings::Settings;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{GiveOutFacts, MoveProof, PlanFile, Refusal, UsageReading};

/// What the plan cannot know when a unit is given out.
#[derive(Debug, Clone, Default)]
pub struct GiveOutInputs {
    pub base_tip: Option<String>,
    pub env_version_checked: bool,
    pub known_requirements: Vec<String>,
}

/// Why a unit was not given out.
#[derive(Debug)]
pub enum GiveOutError {
    Refused(Vec<Refusal>),
    Move(MoveRecordError),
    Core(CoreError),
}

impl From<CoreError> for GiveOutError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

impl From<MoveRecordError> for GiveOutError {
    fn from(e: MoveRecordError) -> Self {
        Self::Move(e)
    }
}

/// Checks usage, then the give-out conditions; on success records the unit as running (R-091, R-039).
#[allow(clippy::too_many_arguments, reason = "the signature is fixed by the unit task")]
pub fn give_out_next(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    unit_id: &str,
    inputs: &GiveOutInputs,
    reading: UsageReading,
    settings: &Settings,
    running_subcenters: &[String],
) -> Result<(), GiveOutError> {
    let stop = check_usage(core, reading, settings, running_subcenters)?;
    let facts = GiveOutFacts {
        statuses: core
            .units()
            .into_iter()
            .filter_map(|u| Some((u.id, u.status?)))
            .collect(),
        base_tip: inputs.base_tip.clone(),
        env_version_checked: inputs.env_version_checked,
        known_requirements: inputs.known_requirements.clone(),
    };
    give_out(plan, unit_id, &facts, &stop).map_err(GiveOutError::Refused)?;
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    record_move_in(core, project, unit_id, UnitStatus::Running, Role::Program, &proof)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_plan::parse_plan;

    const PLAN: &str = "wave = 1\nitem = [{ id = \"P-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]\n\
        unit = [{ id = \"U-1\", item = \"P-1\", title = \"t\", files = [\"a.rs\"], size = 50, check = \"cargo test\", what = \"w\", deps = [DEPS] }]";

    fn inputs() -> GiveOutInputs {
        GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        }
    }

    fn run(name: &str, deps: &str, percent: u32) -> (Result<(), GiveOutError>, Vec<String>, Option<UnitStatus>) {
        let dir = TestDir::new("giveout", name).unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for id in ["U-0", "U-1"] {
            record_move_in(&mut core, "demo", id, UnitStatus::InList, Role::Program, &proof).unwrap();
        }
        let plan = parse_plan(&PLAN.replace("DEPS", deps)).unwrap();
        let before = core.events_after(0).len();
        let result = give_out_next(
            &mut core,
            "demo",
            &plan,
            "U-1",
            &inputs(),
            UsageReading { percent },
            &Settings::default(),
            &[],
        );
        let kinds = core
            .events_after(0)
            .iter()
            .skip(before)
            .map(|r| r.event().kind.clone())
            .collect();
        let status = core.units().iter().find(|u| u.id == "U-1").and_then(|u| u.status);
        (result, kinds, status)
    }

    #[test]
    fn a_unit_without_deps_is_given_out_and_runs() {
        let (result, _, status) = run("ok", "", 10);
        assert!(result.is_ok());
        assert_eq!(status, Some(UnitStatus::Running));
    }

    #[test]
    fn usage_at_stop_records_usage_stop_and_refuses() {
        let (result, kinds, status) = run("stop", "", 99);
        assert!(matches!(result, Err(GiveOutError::Refused(_))));
        assert_eq!(kinds, ["usage_stop", "waiting_notice"]);
        assert_eq!(status, Some(UnitStatus::InList));
    }

    #[test]
    fn an_unfinished_dependency_refuses_with_nothing_recorded() {
        let (result, kinds, status) = run("dep", "\"U-0\"", 10);
        assert!(matches!(result, Err(GiveOutError::Refused(_))));
        assert!(kinds.is_empty());
        assert_eq!(status, Some(UnitStatus::InList));
    }
}
