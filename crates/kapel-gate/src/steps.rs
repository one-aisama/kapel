//! Gate steps: exit codes of steps and aggregation into one run outcome (R-053, R-058).

use kapel_model::RunOutcome;

/// Result of one step; `exit` is `None` when the step did not finish with a code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepResult {
    pub name: String,
    pub exit: Option<i32>,
}

/// Outcome of one step: exit 0 is green, other codes red, no code is no result.
pub fn outcome_of(exit: Option<i32>) -> RunOutcome {
    match exit {
        Some(0) => RunOutcome::Green,
        Some(_) => RunOutcome::Red,
        None => RunOutcome::NoResult,
    }
}

/// Aggregate by the rule red > no result > green; an empty list is no result.
pub fn aggregate(steps: &[StepResult]) -> RunOutcome {
    let mut result = if steps.is_empty() {
        RunOutcome::NoResult
    } else {
        RunOutcome::Green
    };
    for step in steps {
        match outcome_of(step.exit) {
            RunOutcome::Red => return RunOutcome::Red,
            RunOutcome::NoResult => result = RunOutcome::NoResult,
            RunOutcome::Green => {}
        }
    }
    result
}

/// Steps of one gate run. The decision reads only exit codes, never agent text (R-058).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gate {
    pub steps: Vec<StepResult>,
}

impl Gate {
    /// A gate with all declared steps not yet run, so a missing step is never green (R-053).
    pub fn planned<S: Into<String>>(names: impl IntoIterator<Item = S>) -> Self {
        let steps = names
            .into_iter()
            .map(|n| StepResult {
                name: n.into(),
                exit: None,
            })
            .collect();
        Self { steps }
    }

    /// Outcome of the whole gate.
    pub fn outcome(&self) -> RunOutcome {
        aggregate(&self.steps)
    }

    /// Names of the red steps, in order.
    pub fn failed_steps(&self) -> Vec<&str> {
        self.steps
            .iter()
            .filter(|s| outcome_of(s.exit) == RunOutcome::Red)
            .map(|s| s.name.as_str())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(codes: &[Option<i32>]) -> Gate {
        let steps = codes
            .iter()
            .enumerate()
            .map(|(i, e)| StepResult {
                name: format!("s{i}"),
                exit: *e,
            })
            .collect();
        Gate { steps }
    }

    #[test]
    fn all_zero_is_green() {
        assert_eq!(gate(&[Some(0), Some(0)]).outcome(), RunOutcome::Green);
    }

    #[test]
    fn one_non_zero_is_red() {
        assert_eq!(gate(&[Some(0), Some(2)]).outcome(), RunOutcome::Red);
    }

    #[test]
    fn red_beats_no_result() {
        assert_eq!(gate(&[None, Some(1)]).outcome(), RunOutcome::Red);
    }

    #[test]
    fn no_result_beats_green() {
        assert_eq!(gate(&[Some(0), None]).outcome(), RunOutcome::NoResult);
    }

    #[test]
    fn empty_is_no_result() {
        assert_eq!(gate(&[]).outcome(), RunOutcome::NoResult);
    }

    #[test]
    fn failed_steps_keep_order() {
        let g = gate(&[Some(1), Some(0), None, Some(3)]);
        assert_eq!(g.failed_steps(), vec!["s0", "s3"]);
    }

    #[test]
    fn planned_is_no_result_until_filled() {
        let mut g = Gate::planned(["build", "test"]);
        assert_eq!(g.outcome(), RunOutcome::NoResult);
        for s in &mut g.steps {
            s.exit = Some(0);
        }
        assert_eq!(g.outcome(), RunOutcome::Green);
    }

    #[test]
    fn name_text_does_not_decide() {
        let g = Gate {
            steps: vec![StepResult {
                name: "all green".into(),
                exit: Some(1),
            }],
        };
        assert_eq!(g.outcome(), RunOutcome::Red);
    }
}
