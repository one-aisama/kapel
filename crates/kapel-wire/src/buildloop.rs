//! Build loop: the one step function that answers a signal with give-out and line start (R-091).

use crate::linestart::{Executor, LineStart, start_line};
use crate::pick::{LoopContext, give_out_ready};
use crate::status::MoveRecordError;
use kapel_core::core::{Core, CoreError};
use kapel_plan::{Refusal, UsageReading};
use kapel_runs::run::RunId;

/// What the loop is told; each signal is answered by one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Next,
}

/// One thing a step did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepOutcome {
    Started { unit: String, run: RunId },
    StartFailed { unit: String, reason: String },
    Refused { unit: String, refusals: Vec<Refusal> },
    Idle,
}

/// Why a step could not be finished.
#[derive(Debug)]
pub enum LoopError {
    Move(MoveRecordError),
    Core(CoreError),
}

impl From<MoveRecordError> for LoopError {
    fn from(e: MoveRecordError) -> Self {
        Self::Move(e)
    }
}

impl From<CoreError> for LoopError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

/// Answers one signal of the build loop; a step with nothing to report is `Idle` (R-091).
pub fn step(
    core: &mut Core,
    ctx: &LoopContext,
    executor: &mut dyn Executor,
    reading: UsageReading,
    signal: Signal,
) -> Result<Vec<StepOutcome>, LoopError> {
    let mut outcomes = Vec::new();
    match signal {
        Signal::Next => {
            let picked = give_out_ready(core, ctx, reading)?;
            let refused = picked.refused.into_iter();
            outcomes.extend(refused.map(|(unit, refusals)| StepOutcome::Refused { unit, refusals }));
            if let Some(unit) = picked.unit {
                outcomes.push(match start_line(core, ctx.project, executor, &unit)? {
                    LineStart::Started(run) => StepOutcome::Started { unit, run },
                    LineStart::Failed(reason) => StepOutcome::StartFailed { unit, reason },
                });
            }
        }
    }
    if outcomes.is_empty() {
        outcomes.push(StepOutcome::Idle);
    }
    Ok(outcomes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::giveout::GiveOutInputs;
    use crate::linestart::ExecutorStart;
    use crate::testdir::TestDir;
    use kapel_metrics::settings::Settings;
    use kapel_model::UnitStatus;
    use kapel_plan::parse_plan;

    const PLAN: &str = r#"
        wave = 1
        item = [{ id = "P-1", title = "t", parent = ["R-1"], wave = 1 }]
        [[unit]]
        id = "U-1"
        item = "P-1"
        title = "t"
        files = ["a.rs"]
        size = 50
        check = "cargo test"
        what = "w"
    "#;

    /// Never starts a session.
    struct StandIn;

    impl Executor for StandIn {
        fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
            Err("no launch".into())
        }
    }

    #[test]
    fn a_failed_start_is_reported_leaves_the_unit_stuck_and_then_is_idle() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("buildloop", "fail")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
        };
        let mut next = || {
            let reading = UsageReading { percent: 10 };
            let done = step(&mut core, &ctx, &mut StandIn, reading, Signal::Next);
            done.map_err(|e| format!("{e:?}"))
        };
        let failed = StepOutcome::StartFailed {
            unit: "U-1".into(),
            reason: "no launch".into(),
        };
        assert_eq!(next()?, [failed]);
        assert_eq!(next()?, [StepOutcome::Idle]);
        let status = core.units().iter().find(|u| u.id == "U-1").and_then(|u| u.status);
        assert_eq!(status, Some(UnitStatus::Stuck));
        Ok(())
    }
}
