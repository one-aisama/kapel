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
    use crate::buildloop::{LoopError, Signal, StepOutcome, step};
    use crate::gatepath::GatePathError;
    use crate::giveout::GiveOutInputs;
    use crate::linestart::open_run;
    use crate::pick::LoopContext;
    use crate::systemgate::RequiredSettingError;
    use crate::testdir::TestDir;
    use crate::unitdiff::tests::{commit, repository};
    use kapel_core::core::Core;
    use kapel_device::card::Os;
    use kapel_gate::mark::Fingerprint;
    use kapel_gate::review::{ReviewerFacts, Verdict};
    use kapel_gate::steps::{Gate, StepResult};
    use kapel_journal::State;
    use kapel_metrics::settings::Settings;
    use kapel_model::{RunOutcome, UnitStatus};
    use kapel_plan::{PlanFile, UsageReading, parse_plan};
    use std::error::Error;
    use std::path::Path;

    /// The build loop over [`PLAN`] on a real journal.
    struct GatedLoop {
        core: Core,
        plan: PlanFile,
        inputs: GiveOutInputs,
        settings: Settings,
        _dir: TestDir,
    }

    impl GatedLoop {
        fn new(name: &str, settings: Settings) -> Result<Self, Box<dyn Error>> {
            let dir = TestDir::new("gated", name)?;
            Ok(Self {
                core: Core::open(&dir.join("j.jsonl"))?,
                plan: parse_plan(PLAN).map_err(|e| format!("{e:?}"))?,
                inputs: GiveOutInputs {
                    base_tip: Some("abc".into()),
                    env_version_checked: true,
                    known_requirements: vec!["R-1".into()],
                },
                settings,
                _dir: dir,
            })
        }

        fn send(&mut self, signal: Signal) -> Result<Vec<StepOutcome>, LoopError> {
            let ctx = LoopContext {
                plan: &self.plan,
                project: "demo",
                inputs: &self.inputs,
                settings: &self.settings,
                running_subcenters: &[],
            };
            let reading = UsageReading { percent: 10 };
            step(&mut self.core, &ctx, &mut StandIn(None), reading, signal)
        }
    }

    /// The verdict of a fresh reviewer on `tip`.
    fn reviewed(tip: &str, accepted: bool) -> Result<Verdict, Box<dyn Error>> {
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        let verdict = Verdict::record(&facts, Fingerprint::of(tip, "1"), accepted, "text");
        Ok(verdict.map_err(|e| format!("{e:?}"))?)
    }

    /// A green Linux gate of U-1 for `tip` of `repo`, with an accepted review.
    fn green_linux(repo: &Path, base: &str, tip: &str) -> Result<Signal, Box<dyn Error>> {
        let passed = StepResult {
            name: "test".into(),
            exit: Some(0),
        };
        Ok(Signal::Gated {
            unit: "U-1".into(),
            repo: repo.to_path_buf(),
            base: base.into(),
            commit: tip.into(),
            env_version: "1".into(),
            system: Os::Linux,
            gate: Gate { steps: vec![passed] },
            verdict: reviewed(tip, true)?,
        })
    }

    #[test]
    fn without_required_systems_the_step_fails_and_records_nothing() -> Result<(), Box<dyn Error>> {
        let mut run = GatedLoop::new("unset", Settings::default())?;
        run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        let recorded = run.core.events_after(0).len();
        let done = run.send(green_linux(Path::new(""), "abc", "abc")?);
        let unset = RequiredSettingError::NotSet;
        assert!(matches!(done, Err(LoopError::GatePath(GatePathError::Required(e))) if e == unset));
        let events = run.core.events_after(0);
        assert_eq!(events.len(), recorded);
        assert_eq!(State::from_events(events).status("U-1"), Some(UnitStatus::Running));
        assert!(open_run(events, "U-1").is_some());
        Ok(())
    }

    #[test]
    fn a_green_gate_of_the_only_required_system_queues_the_unit() -> Result<(), Box<dyn Error>> {
        let repo = repository("gated-green")?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\n")?;
        let base = commit(&repo)?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\npub fn added() {}\n")?;
        let tip = commit(&repo)?;
        let mut settings = Settings::default();
        settings.change_list("required_systems", &["linux".to_string()], "owner", "start", 1)?;
        let mut run = GatedLoop::new("green", settings)?;
        run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
        let done = run.send(green_linux(&repo, &base, &tip)?);
        let done = done.map_err(|e| format!("{e:?}"))?;
        assert_eq!(done, [StepOutcome::Queued { unit: "U-1".into() }]);
        let events = run.core.events_after(0);
        assert_eq!(State::from_events(events).status("U-1"), Some(UnitStatus::InMergeQueue));
        let of_kind = |kind| events.iter().map(|r| r.event()).filter(move |e| e.kind == kind);
        let marks: Vec<_> = of_kind("system_gate_result").collect();
        assert!(matches!(marks.as_slice(), [e] if e.unit.as_deref() == Some("U-1")));
        assert!(
            marks
                .iter()
                .all(|e| e.data.as_ref().is_some_and(|d| d["system"] == "linux"))
        );
        let finished: Vec<_> = of_kind("run_finished").map(|e| e.outcome).collect();
        assert_eq!(finished, [Some(RunOutcome::Green)]);
        assert!(open_run(events, "U-1").is_none());
        // The same signal again: the run is over, so nothing more is recorded.
        let recorded = events.len();
        let again = run.send(green_linux(&repo, &base, &tip)?);
        assert!(matches!(again, Err(LoopError::NotRunning(u)) if u == "U-1"));
        assert_eq!(run.core.events_after(0).len(), recorded);
        Ok(())
    }

    #[test]
    fn a_gate_that_does_not_pass_goes_to_the_center() -> Result<(), Box<dyn Error>> {
        use RunOutcome::{Green, NoResult, Red};
        use UnitStatus::{AtGate, Running};
        let repo = repository("gated-not-passed")?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\n")?;
        let base = commit(&repo)?;
        std::fs::write(repo.join("lib.rs"), "//! A unit.\npub fn added() {}\n")?;
        let tip = commit(&repo)?;
        for (name, exit, accepted, status, outcome) in [
            ("red", Some(1), true, Running, Red),
            ("rejected", Some(0), false, Running, Green),
            ("no-exit", None, true, AtGate, NoResult),
        ] {
            let mut settings = Settings::default();
            settings.change_list("required_systems", &["linux".to_string()], "owner", "start", 1)?;
            let mut run = GatedLoop::new(name, settings)?;
            run.send(Signal::Next).map_err(|e| format!("{e:?}"))?;
            let mut signal = green_linux(&repo, &base, &tip)?;
            if let Signal::Gated { gate, verdict, .. } = &mut signal {
                gate.steps[0].exit = exit;
                *verdict = reviewed(&tip, accepted)?;
            }
            let done = run.send(signal).map_err(|e| format!("{e:?}"))?;
            assert_eq!(done, [StepOutcome::NeedsCenter { unit: "U-1".into() }], "{name}");
            let events = run.core.events_after(0);
            assert_eq!(State::from_events(events).status("U-1"), Some(status), "{name}");
            let finished = events.iter().map(|r| r.event()).filter(|e| e.kind == "run_finished");
            let finished: Vec<_> = finished.map(|e| e.outcome).collect();
            assert_eq!(finished, [Some(outcome)], "{name}");
            assert!(open_run(events, "U-1").is_none(), "{name}");
        }
        Ok(())
    }
}
