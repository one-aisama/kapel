//! Each template step is passed only by its check (R-109).

use crate::description::Description;
use crate::retelling::{self, Retelling};
use crate::skeleton::Skeleton;
use crate::stack::StackRecord;
use crate::structure::Structure;
use crate::template::{OrderError, Progress, Step};
use kapel_model::outcome::RunOutcome;
use kapel_word::OwnerWord;

/// What is shown to pass a step; one variant per template step.
#[derive(Debug, Clone, Copy)]
pub enum Evidence<'a> {
    Description(&'a Description),
    Principles(&'a [String]),
    /// The outcome of the requirements form check (R-025).
    Requirements {
        form_check: RunOutcome,
    },
    ViewConfirmation {
        project: &'a str,
        retelling: &'a Retelling,
        words: &'a [OwnerWord],
    },
    Stack {
        project: &'a str,
        record: &'a StackRecord,
        words: &'a [OwnerWord],
    },
    /// The diagrams and the requirements baseline version they must be tied to (R-030).
    Structure {
        structure: &'a Structure,
        baseline: u32,
    },
    Skeleton(&'a Skeleton),
    BaseVersion {
        number: u32,
        review_passed: bool,
    },
    Plan {
        items: usize,
    },
}

impl Evidence<'_> {
    /// The step this evidence is for.
    pub fn step(&self) -> Step {
        match self {
            Self::Description(_) => Step::Description,
            Self::Principles(_) => Step::Principles,
            Self::Requirements { .. } => Step::Requirements,
            Self::ViewConfirmation { .. } => Step::ViewConfirmation,
            Self::Stack { .. } => Step::Stack,
            Self::Structure { .. } => Step::Structure,
            Self::Skeleton(_) => Step::Skeleton,
            Self::BaseVersion { .. } => Step::BaseVersion,
            Self::Plan { .. } => Step::Plan,
        }
    }

    /// Whether the evidence satisfies the check of its step.
    pub fn passes(&self) -> bool {
        match *self {
            Self::Description(description) => description.problems().is_empty(),
            Self::Principles(principles) => principles.iter().any(|text| !text.trim().is_empty()),
            Self::Requirements { form_check } => form_check == RunOutcome::Green,
            Self::ViewConfirmation {
                project,
                retelling,
                words,
            } => retelling::confirmed(project, retelling, words),
            Self::Stack { project, record, words } => record.chosen(project, words).is_some(),
            Self::Structure { structure, baseline } => {
                baseline > 0 && structure.missing().is_empty() && structure.tied_to(baseline)
            }
            Self::Skeleton(skeleton) => skeleton.ready(),
            Self::BaseVersion { number, review_passed } => number > 0 && review_passed,
            Self::Plan { items } => items > 0,
        }
    }
}

/// Why the template does not advance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepError {
    Order(OrderError),
    CheckFailed(Step),
}

/// Completes the step of the evidence: first the order, then the check; on failure nothing changes.
pub fn advance(progress: &mut Progress, evidence: &Evidence) -> Result<Step, StepError> {
    let step = evidence.step();
    let mut advanced = progress.clone();
    advanced.complete(step).map_err(StepError::Order)?;
    if !evidence.passes() {
        return Err(StepError::CheckFailed(step));
    }
    *progress = advanced;
    Ok(step)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::Diagram;

    fn check(evidence: Evidence, step: Step, passes: bool) {
        assert_eq!(evidence.step(), step);
        assert_eq!(evidence.passes(), passes, "{evidence:?}");
    }

    #[test]
    fn principles_need_one_non_blank() {
        let good = [" ".to_string(), "tests first".to_string()];
        check(Evidence::Principles(&good), Step::Principles, true);
        check(Evidence::Principles(&good[..1]), Step::Principles, false);
        check(Evidence::Principles(&[]), Step::Principles, false);
    }

    #[test]
    fn requirements_need_a_green_form_check() {
        for form_check in [RunOutcome::Green, RunOutcome::Red, RunOutcome::NoResult] {
            let passes = form_check == RunOutcome::Green;
            check(Evidence::Requirements { form_check }, Step::Requirements, passes);
        }
    }

    #[test]
    fn base_version_needs_a_number_and_a_passed_review() {
        for (number, review_passed, passes) in [(1, true, true), (0, true, false), (1, false, false)] {
            let evidence = Evidence::BaseVersion { number, review_passed };
            check(evidence, Step::BaseVersion, passes);
        }
    }

    #[test]
    fn structure_needs_both_diagrams_tied_to_the_baseline() {
        let diagram = Some(Diagram {
            text: "core, store".into(),
            baseline: None,
        });
        let untied = Structure {
            system_in_environment: diagram.clone(),
            major_parts: diagram,
        };
        let tied = |number| {
            let mut told = untied.clone();
            told.tie(number);
            told
        };
        let one_missing = Structure {
            major_parts: None,
            ..tied(2)
        };
        for (structure, baseline, passes) in [
            (&tied(2), 2, true),
            (&untied, 2, false),
            (&tied(1), 2, false),
            (&tied(0), 0, false),
            (&one_missing, 2, false),
        ] {
            let evidence = Evidence::Structure { structure, baseline };
            check(evidence, Step::Structure, passes);
        }
    }

    #[test]
    fn plan_needs_an_item() {
        check(Evidence::Plan { items: 1 }, Step::Plan, true);
        check(Evidence::Plan { items: 0 }, Step::Plan, false);
    }

    const GOOD_PLAN: Evidence = Evidence::Plan { items: 1 };

    #[test]
    fn good_evidence_for_the_next_step_advances() {
        let mut progress = Progress::default();
        for step in Step::all().into_iter().take(Step::Plan as usize) {
            assert_eq!(progress.complete(step), Ok(()));
        }
        assert_eq!(advance(&mut progress, &GOOD_PLAN), Ok(Step::Plan));
        assert_eq!(progress.next(), None);
    }

    #[test]
    fn a_failed_check_keeps_progress() {
        let mut progress = Progress::default();
        assert_eq!(progress.complete(Step::Description), Ok(()));
        let before = progress.clone();
        let result = advance(&mut progress, &Evidence::Principles(&[]));
        assert_eq!(result, Err(StepError::CheckFailed(Step::Principles)));
        assert_eq!(progress, before);
    }

    #[test]
    fn a_later_step_with_good_evidence_is_rejected_as_skipping() {
        let mut progress = Progress::default();
        let skipped = OrderError::Skipped {
            expected: Step::Description,
        };
        assert_eq!(advance(&mut progress, &GOOD_PLAN), Err(StepError::Order(skipped)));
        assert_eq!(progress, Progress::default());
    }
}
