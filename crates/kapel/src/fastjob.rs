//! What the fast checks of a commit are asked, how they end and which steps they list (R-050, R-052).

use std::path::PathBuf;

use kapel_gate::steps::Gate;
use kapel_project::fastchecks::FastChecks;
use kapel_runs::local::{Limiter, Step};

/// What the fast checks of one commit are run from.
#[derive(Debug, Clone)]
pub struct FastAsk {
    pub repo: PathBuf,
    pub units: PathBuf,
    pub unit: String,
    /// The change `base..commit` is what the checks are about.
    pub base: String,
    pub commit: String,
    pub checks: FastChecks,
    /// The unit's own check from the plan; blank means none.
    pub unit_check: String,
    pub code_map: Option<String>,
    /// Time limit of the unit check when no fast step declares one.
    pub default_timeout_secs: u64,
    pub limiter: Limiter,
    pub project: String,
}

/// How the fast checks ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastRun {
    /// Every step in order; one that did not run has no exit code.
    pub gate: Gate,
    /// The end of the output of the first red step.
    pub red_output: Option<String>,
    pub limiter_busy: bool,
}

/// The after-edit steps, the declared fast steps, then the unit check when it is not blank.
pub fn fast_steps(ask: &FastAsk) -> Vec<Step> {
    let declared = ask.checks.after_edit.iter().chain(&ask.checks.steps);
    let longest = declared.clone().map(|step| step.timeout).max();
    let mut steps: Vec<Step> = declared
        .map(|step| Step {
            name: step.name.clone(),
            run: step.run.clone(),
            heavy: step.heavy,
            timeout_secs: step.timeout,
        })
        .collect();
    if !ask.unit_check.trim().is_empty() {
        steps.push(Step {
            name: "unit check".to_owned(),
            run: ask.unit_check.clone(),
            heavy: true,
            timeout_secs: longest.unwrap_or(ask.default_timeout_secs),
        });
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_project::localproject::GateStep;

    fn step(name: &str, timeout: u64) -> GateStep {
        GateStep {
            name: name.to_owned(),
            run: format!("run-{name}"),
            list: None,
            heavy: false,
            windows: false,
            timeout,
        }
    }

    fn ask(after_edit: Vec<GateStep>, steps: Vec<GateStep>, unit_check: &str) -> FastAsk {
        FastAsk {
            repo: PathBuf::from("repo"),
            units: PathBuf::from("units"),
            unit: "U-1".to_owned(),
            base: "base".to_owned(),
            commit: "commit".to_owned(),
            checks: FastChecks {
                after_edit,
                steps,
                select: None,
                selected: None,
                wider: None,
            },
            unit_check: unit_check.to_owned(),
            code_map: None,
            default_timeout_secs: 70,
            limiter: Limiter::default(),
            project: "demo".to_owned(),
        }
    }

    fn listed(ask: &FastAsk) -> Vec<(String, String, bool, u64)> {
        let steps = fast_steps(ask).into_iter();
        steps
            .map(|step| (step.name, step.run, step.heavy, step.timeout_secs))
            .collect()
    }

    fn want(name: &str, run: &str, heavy: bool, timeout: u64) -> (String, String, bool, u64) {
        (name.to_owned(), run.to_owned(), heavy, timeout)
    }

    #[test]
    fn after_edit_steps_then_fast_steps_then_the_unit_check_with_the_longest_limit() {
        let ask = ask(vec![step("lint", 10)], vec![step("build", 40)], "check");
        let wanted = [
            want("lint", "run-lint", false, 10),
            want("build", "run-build", false, 40),
            want("unit check", "check", true, 40),
        ];
        assert_eq!(listed(&ask), wanted);
    }

    #[test]
    fn a_blank_unit_check_is_not_listed() {
        let ask = ask(vec![], vec![step("build", 40)], " \n");
        assert_eq!(listed(&ask), [want("build", "run-build", false, 40)]);
    }

    #[test]
    fn without_declared_steps_the_unit_check_gets_the_default_limit() {
        let ask = ask(vec![], vec![], "check");
        assert_eq!(listed(&ask), [want("unit check", "check", true, 70)]);
    }
}
