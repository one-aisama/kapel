//! Each template step is passed only by its check (R-109).

use crate::description::Description;
use crate::retelling::{self, Retelling};
use crate::skeleton::Skeleton;
use crate::stack::StackRecord;
use crate::structure::Structure;
use crate::template::Step;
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
    Structure(&'a Structure),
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
            Self::Structure(_) => Step::Structure,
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
            Self::Structure(structure) => structure.missing().is_empty(),
            Self::Skeleton(skeleton) => skeleton.ready(),
            Self::BaseVersion { number, review_passed } => number > 0 && review_passed,
            Self::Plan { items } => items > 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn plan_needs_an_item() {
        check(Evidence::Plan { items: 1 }, Step::Plan, true);
        check(Evidence::Plan { items: 0 }, Step::Plan, false);
    }
}
