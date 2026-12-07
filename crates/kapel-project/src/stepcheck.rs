//! Each template step is passed only by its check (R-109).

use crate::description::Description;
use crate::retelling::{self, Retelling};
use crate::rulescore::RulesCore;
use crate::rulessource::OwnRules;
use crate::skeleton::Skeleton;
use crate::stack::StackRecord;
use crate::structure::Structure;
use crate::template::{OrderError, Progress, Step};
use kapel_env::rulescore::CoreCheck;
use kapel_metrics::Settings;
use kapel_model::outcome::RunOutcome;
use kapel_word::OwnerWord;

/// What is shown to pass a step; one variant per template step.
#[derive(Debug, Clone, Copy)]
pub enum Evidence<'a> {
    Description(&'a Description),
    /// The principles and what builds the rules core from them, with the setting of its limit.
    Principles {
        principles: &'a [String],
        /// The caller's own set of code rules; without one the built-in general set (R-095).
        code_rules: Option<OwnRules<'a>>,
        settings: &'a Settings,
    },
    /// The outcome of the requirements form check (R-025).
    Requirements {
        form_check: RunOutcome,
        /// The topics of the project's system that no requirement names and no "not relevant" line covers (R-148).
        uncovered_topics: &'a [String],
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
            Self::Principles { .. } => Step::Principles,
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
            Self::Principles { principles, .. } => has_principle(principles) && self.core_refusal().is_none(),
            Self::Requirements {
                form_check,
                uncovered_topics,
            } => form_check == RunOutcome::Green && uncovered_topics.is_empty(),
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

    /// Why the rules core of Principles evidence with a principle is refused: over its limit (R-085)
    /// or not built, because the built-in rules cannot be loaded.
    fn core_refusal(&self) -> Option<StepError> {
        match *self {
            Self::Principles {
                principles,
                code_rules,
                settings,
            } if has_principle(principles) => {
                match RulesCore::for_template(principles, code_rules.map(|own| own.rules())) {
                    Ok(core) => {
                        let check = core.check(settings);
                        check.is_red().then_some(StepError::CoreOverLimit(check))
                    }
                    Err(_) => Some(StepError::BuiltInRulesBroken),
                }
            }
            _ => None,
        }
    }
}

fn has_principle(principles: &[String]) -> bool {
    principles.iter().any(|text| !text.trim().is_empty())
}

/// Why the template does not advance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepError {
    Order(OrderError),
    CheckFailed(Step),
    /// The requirements do not cover this topic, the first uncovered one (R-148).
    TopicUncovered(String),
    /// The rules core is longer than its limit; the check holds both numbers.
    CoreOverLimit(CoreCheck),
    /// The built-in general code rules cannot be loaded, so there is no rules core.
    BuiltInRulesBroken,
}

/// Completes the step of the evidence: first the order, then the check; on failure nothing changes.
pub fn advance(progress: &mut Progress, evidence: &Evidence) -> Result<Step, StepError> {
    let step = evidence.step();
    let mut advanced = progress.clone();
    advanced.complete(step).map_err(StepError::Order)?;
    if let Some(refusal) = evidence.core_refusal() {
        return Err(refusal);
    }
    if let Evidence::Requirements {
        form_check: RunOutcome::Green,
        uncovered_topics: [topic, ..],
    } = *evidence
    {
        return Err(StepError::TopicUncovered(topic.clone()));
    }
    let passed = match *evidence {
        // The core was checked just above; `passes` would build it again.
        Evidence::Principles { principles, .. } => has_principle(principles),
        _ => evidence.passes(),
    };
    if !passed {
        return Err(StepError::CheckFailed(step));
    }
    *progress = advanced;
    Ok(step)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;
    use crate::structure::Diagram;

    fn check(evidence: Evidence, step: Step, passes: bool) {
        assert_eq!(evidence.step(), step);
        assert_eq!(evidence.passes(), passes, "{evidence:?}");
    }

    #[test]
    fn principles_need_one_non_blank() {
        let good = [" ".to_string(), "tests first".to_string()];
        let sample = Sample::sound();
        for (principles, passes) in [(&good[..], true), (&good[..1], false), (&[], false)] {
            check(sample.principles_evidence(principles), Step::Principles, passes);
        }
    }

    #[test]
    fn requirements_need_a_green_form_check() {
        for form_check in [RunOutcome::Green, RunOutcome::Red, RunOutcome::NoResult] {
            let passes = form_check == RunOutcome::Green;
            let evidence = Evidence::Requirements {
                form_check,
                uncovered_topics: &[],
            };
            check(evidence, Step::Requirements, passes);
        }
    }

    #[test]
    fn requirements_with_an_uncovered_topic_are_refused_naming_it() {
        let topics = ["security".to_string(), "usability".to_string()];
        let evidence = |uncovered_topics| Evidence::Requirements {
            form_check: RunOutcome::Green,
            uncovered_topics,
        };
        check(evidence(&topics[..1]), Step::Requirements, false);
        let mut progress = Progress::default();
        for step in [Step::Description, Step::Principles] {
            assert_eq!(progress.complete(step), Ok(()));
        }
        let refusal = advance(&mut progress, &evidence(&topics));
        assert_eq!(refusal, Err(StepError::TopicUncovered("security".to_string())));
        check(evidence(&[]), Step::Requirements, true);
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
        let sample = Sample::sound();
        let result = advance(&mut progress, &sample.principles_evidence(&[]));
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
