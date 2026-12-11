//! A sound sample project "p" that passes every template step, for tests (R-109).

use crate::description::{Description, Scenario};
use crate::retelling::Retelling;
use crate::rulessource::OwnRules;
use crate::skeleton::{PartRun, Skeleton};
use crate::stack::{Decision, StackOption, StackRecord};
use crate::stepcheck::Evidence;
use crate::structure::{Diagram, Structure};
use kapel_env::coderules::{CodeRule, CodeRules, RuleScope};
use kapel_metrics::Settings;
use kapel_model::outcome::RunOutcome;
use kapel_word::{OwnerWord, Subject, Verdict, WordKind};

const PROJECT: &str = "p";

/// What the sample project shows to pass the template.
pub(crate) struct Sample {
    pub(crate) description: Description,
    pub(crate) principles: Vec<String>,
    pub(crate) code_rules: CodeRules,
    pub(crate) settings: Settings,
    pub(crate) retelling: Retelling,
    /// In journal order: the view word on the retelling, then the stack word.
    pub(crate) words: Vec<OwnerWord>,
    pub(crate) stack: StackRecord,
    pub(crate) structure: Structure,
    pub(crate) skeleton: Skeleton,
}

fn yes(kind: WordKind, target: &str) -> OwnerWord {
    OwnerWord {
        kind,
        text: "so be it".into(),
        subject: Subject {
            project: PROJECT.into(),
            target: target.into(),
        },
        at_ms: 1,
        verdict: Some(Verdict::Yes),
        reason: None,
        plan_change: None,
    }
}

fn code_rule(id: &str, scope: RuleScope) -> CodeRule {
    CodeRule {
        id: id.into(),
        scope,
        text: "placeholder text".into(),
        kinds: vec![],
        min_unit_lines: 0,
    }
}

fn option(name: &str, comparison: &str) -> StackOption {
    StackOption {
        name: name.into(),
        comparison: comparison.into(),
    }
}

impl Sample {
    pub(crate) fn sound() -> Self {
        let retelling = Retelling {
            number: 1,
            text: "a todo list that works offline".into(),
            open: Vec::new(),
        };
        let words = vec![
            yes(WordKind::View, &retelling.target()),
            yes(WordKind::Stack, StackRecord::target()),
        ];
        let diagram = |text: &str| {
            Some(Diagram {
                text: text.into(),
                baseline: Some(1),
            })
        };
        let green = Some(PartRun {
            command: "make".into(),
            outcome: Some(RunOutcome::Green),
        });
        Self {
            description: Description {
                task: "a todo list".into(),
                goal: "track tasks".into(),
                in_scope: vec!["adding tasks".into()],
                out_of_scope: vec!["sharing".into()],
                scenarios: vec![Scenario {
                    text: "add a task".into(),
                    check: "the task is listed".into(),
                }],
                constraints: vec!["works offline".into()],
                unclear: Vec::new(),
                kinds: Vec::new(),
            },
            principles: vec!["tests first".into()],
            code_rules: CodeRules::new(vec![
                code_rule("general-rule", RuleScope::General),
                code_rule("own-rule", RuleScope::ProjectOnly),
            ])
            .expect("sound code rules"),
            settings: Settings::default(),
            retelling,
            words,
            stack: StackRecord {
                context: "a command line tool".into(),
                options: vec![option("Rust", "fast"), option("Go", "simple")],
                recommended: 0,
                consequences: "longer builds".into(),
                decision: Some(Decision::Owner { option: 0 }),
                existing: false,
            },
            structure: Structure {
                system_in_environment: diagram("user -> system"),
                major_parts: diagram("core, store"),
            },
            skeleton: Skeleton {
                build: green.clone(),
                linter: green.clone(),
                tests: green,
            },
        }
    }

    /// The Principles evidence of the given principles with the sample's own code rules and settings.
    pub(crate) fn principles_evidence<'a>(&'a self, principles: &'a [String]) -> Evidence<'a> {
        Evidence::Principles {
            principles,
            code_rules: OwnRules::new("sample-rules", &self.code_rules),
            settings: &self.settings,
        }
    }

    /// The evidence of all nine steps, in template order.
    pub(crate) fn evidence(&self) -> [Evidence<'_>; 9] {
        [
            Evidence::Description(&self.description),
            self.principles_evidence(&self.principles),
            Evidence::Requirements {
                form_check: RunOutcome::Green,
                uncovered_topics: &[],
            },
            Evidence::ViewConfirmation {
                project: PROJECT,
                retelling: &self.retelling,
                words: &self.words,
            },
            Evidence::BaseVersion {
                number: 1,
                review_passed: true,
            },
            Evidence::Stack {
                project: PROJECT,
                record: &self.stack,
                words: &self.words,
            },
            Evidence::Structure {
                structure: &self.structure,
                baseline: 1,
            },
            Evidence::Skeleton(&self.skeleton),
            Evidence::Plan { items: 1 },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stepcheck::advance;
    use crate::template::{Progress, Step};

    #[test]
    fn the_sample_passes_all_nine_steps_in_order() {
        let sample = Sample::sound();
        let mut progress = Progress::default();
        for (step, evidence) in Step::all().into_iter().zip(sample.evidence()) {
            assert_eq!(advance(&mut progress, &evidence), Ok(step), "{evidence:?}");
        }
        assert_eq!(progress.next(), None);
    }
}
