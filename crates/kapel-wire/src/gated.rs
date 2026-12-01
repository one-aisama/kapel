//! Build loop: a gate result of one system is answered together with the review verdict (R-050, R-133, R-058).

use crate::buildloop::{LoopError, StepOutcome, end_run_at_gate};
use crate::gatepath::{GateInput, settle_unit_gate};
use crate::pick::LoopContext;
use crate::systemgate::{CommitSettled, record_system_mark, system_store};
use kapel_core::core::Core;
use kapel_device::card::Os;
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::review::Verdict;
use kapel_gate::steps::Gate;
use kapel_model::UnitStatus;

/// Ends the run of a running unit with the gate of `system`, records that system's mark and settles the unit by the
/// journalled marks over the required systems. A unit left waiting for a further system goes to the center: its run
/// is over and the loop has no other source of that result. The caller batches the step (R-099).
pub(crate) fn gated(
    core: &mut Core,
    ctx: &LoopContext,
    input: &GateInput,
    system: Os,
    gate: &Gate,
    verdict: &Verdict,
) -> Result<StepOutcome, LoopError> {
    let mark = GateMark::from_gate(gate, Fingerprint::of(input.commit, input.env_version));
    end_run_at_gate(core, ctx.project, input.unit, mark.outcome())?;
    let mut store = system_store(core.events_after(0))?;
    record_system_mark(core, &mut store, input.unit, system, mark)?;
    let settled = settle_unit_gate(core, input, &store, ctx.settings, verdict)?;
    let unit = input.unit.to_string();
    Ok(if settled == CommitSettled::Settled(UnitStatus::InMergeQueue) {
        StepOutcome::Queued { unit }
    } else {
        StepOutcome::NeedsCenter { unit }
    })
}

#[cfg(test)]
mod tests {
    use crate::buildloop::tests::{PLAN, StandIn};
    use crate::buildloop::{LoopError, Signal, step};
    use crate::gatepath::GatePathError;
    use crate::giveout::GiveOutInputs;
    use crate::linestart::open_run;
    use crate::pick::LoopContext;
    use crate::systemgate::RequiredSettingError;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_device::card::Os;
    use kapel_gate::mark::Fingerprint;
    use kapel_gate::review::{ReviewerFacts, Verdict};
    use kapel_gate::steps::{Gate, StepResult};
    use kapel_journal::State;
    use kapel_metrics::settings::Settings;
    use kapel_model::UnitStatus;
    use kapel_plan::{UsageReading, parse_plan};
    use std::path::PathBuf;

    #[test]
    fn without_required_systems_the_step_fails_and_records_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("gated", "unset")?;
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
        let send = |core: &mut Core, signal| {
            let reading = UsageReading { percent: 10 };
            step(core, &ctx, &mut StandIn(None), reading, signal)
        };
        send(&mut core, Signal::Next).map_err(|e| format!("{e:?}"))?;
        let recorded = core.events_after(0).len();
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        let verdict = Verdict::record(&facts, Fingerprint::of("abc", "1"), true, "text");
        let passed = StepResult {
            name: "test".into(),
            exit: Some(0),
        };
        let signal = Signal::Gated {
            unit: "U-1".into(),
            repo: PathBuf::new(),
            base: "abc".into(),
            commit: "abc".into(),
            env_version: "1".into(),
            system: Os::Linux,
            gate: Gate { steps: vec![passed] },
            verdict: verdict.map_err(|e| format!("{e:?}"))?,
        };
        let done = send(&mut core, signal);
        let unset = RequiredSettingError::NotSet;
        assert!(matches!(done, Err(LoopError::GatePath(GatePathError::Required(e))) if e == unset));
        let events = core.events_after(0);
        assert_eq!(events.len(), recorded);
        assert_eq!(State::from_events(events).status("U-1"), Some(UnitStatus::Running));
        assert!(open_run(events, "U-1").is_some());
        Ok(())
    }
}
