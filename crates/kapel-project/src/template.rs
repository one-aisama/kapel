//! The new-project template as ordered steps (R-109).

use serde::{Deserialize, Serialize};

/// A step of the new-project template, declared in the order of passing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Description,
    Principles,
    Requirements,
    ViewConfirmation,
    BaseVersion,
    Stack,
    Structure,
    Skeleton,
    Plan,
}

impl Step {
    /// All steps in template order.
    pub fn all() -> [Step; 9] {
        [
            Step::Description,
            Step::Principles,
            Step::Requirements,
            Step::ViewConfirmation,
            Step::BaseVersion,
            Step::Stack,
            Step::Structure,
            Step::Skeleton,
            Step::Plan,
        ]
    }

    /// Short English name of the step.
    pub fn label(self) -> &'static str {
        match self {
            Step::Description => "Description",
            Step::Principles => "Principles",
            Step::Requirements => "Requirements",
            Step::ViewConfirmation => "View confirmation",
            Step::BaseVersion => "Base version",
            Step::Stack => "Stack",
            Step::Structure => "Structure",
            Step::Skeleton => "Skeleton",
            Step::Plan => "Plan",
        }
    }

    /// One sentence naming the check of the step.
    pub fn check_text(self) -> &'static str {
        match self {
            Step::Description => "The description has its four parts and no unclear mark without a question.",
            Step::Principles => "The principles on quality and checks are not empty.",
            Step::Requirements => "The requirements form check passed.",
            Step::ViewConfirmation => "The owner's word confirms the view.",
            Step::BaseVersion => "The base version has a number and the project review passed.",
            Step::Stack => "The owner's word chose the stack.",
            Step::Structure => "Both structure diagrams are present.",
            Step::Skeleton => "The build, linter and tests run green.",
            Step::Plan => "The plan has at least one item.",
        }
    }
}

/// Why a step cannot be completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderError {
    /// An earlier step is not done yet.
    Skipped {
        expected: Step,
    },
    AlreadyDone,
}

/// How far a project has passed the template.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    done: usize,
}

impl Progress {
    /// The step to pass now; `None` when all are done.
    pub fn next(&self) -> Option<Step> {
        Step::all().get(self.done).copied()
    }

    /// Completes the next step; any other step is refused and nothing changes.
    pub fn complete(&mut self, step: Step) -> Result<(), OrderError> {
        match self.next() {
            Some(expected) if step == expected => {
                self.done += 1;
                Ok(())
            }
            // Steps are declared in template order, so the discriminant is the position.
            Some(expected) if step as usize > self.done => Err(OrderError::Skipped { expected }),
            _ => Err(OrderError::AlreadyDone),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nine_steps_in_order_succeed() {
        let mut progress = Progress::default();
        for step in Step::all() {
            assert_eq!(progress.next(), Some(step));
            assert_eq!(progress.complete(step), Ok(()));
        }
        assert_eq!(progress.next(), None);
    }

    #[test]
    fn stack_comes_after_the_baseline_version() {
        let position = |wanted| Step::all().iter().position(|step| *step == wanted);
        let order = [
            Step::Requirements,
            Step::ViewConfirmation,
            Step::BaseVersion,
            Step::Stack,
            Step::Structure,
            Step::Skeleton,
            Step::Plan,
        ];
        assert!(order.map(position).is_sorted_by(|a, b| a < b));
    }

    #[test]
    fn skipping_any_step_is_rejected() {
        let mut progress = Progress::default();
        for expected in Step::all() {
            let before = progress.clone();
            for later in Step::all().into_iter().skip(before.done + 1) {
                assert_eq!(progress.complete(later), Err(OrderError::Skipped { expected }));
                assert_eq!(progress, before);
            }
            assert_eq!(progress.complete(expected), Ok(()));
        }
    }

    #[test]
    fn repeating_a_done_step_is_rejected() {
        let mut progress = Progress::default();
        for (index, step) in Step::all().into_iter().enumerate() {
            assert_eq!(progress.complete(step), Ok(()));
            let before = progress.clone();
            for done in Step::all().into_iter().take(index + 1) {
                assert_eq!(progress.complete(done), Err(OrderError::AlreadyDone));
                assert_eq!(progress, before);
            }
        }
    }
}
