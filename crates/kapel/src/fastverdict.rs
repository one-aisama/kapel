//! The record of ended fast checks and what follows them: hand in, or send a red back (R-050, R-052).

use kapel_core::core::{Core, CoreError};
use kapel_journal::Event;
use kapel_model::RunOutcome;
use serde_json::{Value, json};

use crate::fastjob::{FastAsk, FastRun};
use crate::recover::program_event;

/// What follows ended fast checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterFast {
    HandIn,
    /// The message that returns the red to the executor.
    SendBack(String),
}

fn event(ask: &FastAsk, kind: &str, data: Value) -> Event {
    Event {
        data: Some(data),
        ..program_event(&ask.project, kind, Some(&ask.unit))
    }
}

/// Journals an `after_edit_check` for each after-edit step that ran, then the `fast_checks` of the commit.
pub fn record(core: &mut Core, ask: &FastAsk, run: &FastRun) -> Result<(), CoreError> {
    let steps = run.gate.steps.iter();
    core.batch(|core| {
        // The after-edit steps come first; one that did not run has no exit code to record.
        for step in steps.clone().take(ask.checks.after_edit.len()) {
            if let Some(exit) = step.exit {
                let data = json!({"step": step.name, "exit": exit});
                core.record(event(ask, "after_edit_check", data))?;
            }
        }
        let steps: Vec<Value> = steps.map(|s| json!({"step": s.name, "exit": s.exit})).collect();
        let data = json!({"commit": ask.commit, "steps": steps, "outcome": run.gate.outcome()});
        core.record(event(ask, "fast_checks", data)).map(drop)
    })
}

/// Only the first red of a session goes back; a second one is handed in, so the gate and the counter judge it.
pub fn after_fast(run: &FastRun, sent_back: bool) -> AfterFast {
    if run.gate.outcome() != RunOutcome::Red || sent_back {
        return AfterFast::HandIn;
    }
    let step = run.gate.failed_steps().first().copied().unwrap_or_default();
    let output = run.red_output.as_deref().unwrap_or_default();
    AfterFast::SendBack(format!(
        "The fast checks of your commit failed at the step \"{step}\". Fix it, commit all your work \
         and end your turn. The output of the step:\n{output}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_gate::steps::Gate;
    use kapel_project::fastchecks::FastChecks;
    use kapel_project::localproject::GateStep;
    use kapel_runs::local::Limiter;

    /// A run of the steps `lint`, `types` and `build` with these exits.
    fn run(exits: [Option<i32>; 3]) -> FastRun {
        let mut gate = Gate::planned(["lint", "types", "build"]);
        for (step, exit) in gate.steps.iter_mut().zip(exits) {
            step.exit = exit;
        }
        FastRun {
            gate,
            red_output: Some("broken\n".to_owned()),
            limiter_busy: false,
        }
    }

    /// An ask whose first two steps are the after-edit ones.
    fn ask() -> FastAsk {
        let step = |name: &str| GateStep {
            name: name.to_owned(),
            run: "true".to_owned(),
            list: None,
            heavy: false,
            windows: false,
            timeout: 30,
        };
        FastAsk {
            repo: "repo".into(),
            units: "units".into(),
            unit: "U-1".to_owned(),
            base: "base".to_owned(),
            commit: "c1".to_owned(),
            checks: FastChecks {
                after_edit: vec![step("lint"), step("types")],
                steps: vec![step("build")],
                select: None,
                selected: None,
                wider: None,
            },
            unit_check: String::new(),
            code_map: None,
            default_timeout_secs: 70,
            limiter: Limiter::default(),
            project: "demo".to_owned(),
        }
    }

    #[test]
    fn the_journal_gets_each_after_edit_step_that_ran_and_the_fast_checks() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-fastverdict", "journal")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let opened = core.events_after(0).len();
        record(&mut core, &ask(), &run([Some(2), None, None]))?;
        let events = core.events_after(0)[opened..].iter().map(|e| e.event());
        let got: Vec<_> = events
            .map(|e| (e.kind.as_str(), e.project.as_str(), e.unit.as_deref(), e.data.clone()))
            .collect();
        let lint = json!({"step": "lint", "exit": 2});
        let steps = json!([
            {"step": "lint", "exit": 2},
            {"step": "types", "exit": null},
            {"step": "build", "exit": null},
        ]);
        let fast = json!({"commit": "c1", "steps": steps, "outcome": "red"});
        let want = [("after_edit_check", lint), ("fast_checks", fast)];
        assert_eq!(got, want.map(|(kind, data)| (kind, "demo", Some("U-1"), Some(data))));
        Ok(())
    }

    #[test]
    fn only_the_first_red_goes_back_with_its_step_and_output() {
        let red = run([Some(0), Some(2), None]);
        let first = after_fast(&red, false);
        let message = match &first {
            AfterFast::SendBack(message) => message.as_str(),
            AfterFast::HandIn => "",
        };
        assert!(message.contains("the step \"types\""), "{message}");
        assert!(message.ends_with("\nbroken\n"), "{message}");
        assert_eq!(after_fast(&red, true), AfterFast::HandIn);
    }

    #[test]
    fn green_or_no_result_is_handed_in() {
        for exits in [[Some(0); 3], [Some(0), None, None]] {
            assert_eq!(after_fast(&run(exits), false), AfterFast::HandIn, "{exits:?}");
        }
    }
}
