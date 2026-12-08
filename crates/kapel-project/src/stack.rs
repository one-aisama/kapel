//! The stack choice record, its problems and the chosen stack (R-029).

use kapel_word::{OwnerWord, Verdict, WordKind};
use serde::{Deserialize, Serialize};

/// One stack the agent offers, with how it compares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackOption {
    pub name: String,
    pub comparison: String,
}

/// Who picked the option; an option is a position in the record's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// The owner chose.
    Owner { option: usize },
    /// The owner said "pick it yourself" and the agent picked.
    PickItYourself { option: usize },
}

/// The record of the stack choice: context, options, decision and consequences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackRecord {
    pub context: String,
    pub options: Vec<StackOption>,
    pub recommended: usize,
    pub consequences: String,
    pub decision: Option<Decision>,
    /// Set by the program, never read from the file: the project is an existing one that runs the template, so the
    /// repository's own stack may be the one option (R-111).
    #[serde(skip)]
    pub existing: bool,
}

/// One finding about a stack record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackProblem {
    MissingContext,
    /// There are not 2 or 3 options, nor the one stack of an existing repository.
    OptionCount,
    /// The option has a blank name or a blank comparison.
    BlankOption(usize),
    RecommendationOutside,
    MissingDecision,
    DecisionOutside,
    MissingConsequences,
}

/// The text of the owner's word that leaves the pick to the agent.
const PICK_IT_YOURSELF: &str = "Pick it yourself";

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

impl StackRecord {
    /// The subject target under which the owner's word on the stack is recorded.
    pub fn target() -> &'static str {
        "stack"
    }

    /// The chosen option: the record is complete, the latest stack word is not a no and the decision agrees with its
    /// text; `words` are in journal order.
    pub fn chosen(&self, project: &str, words: &[OwnerWord]) -> Option<&StackOption> {
        if !self.problems().is_empty() {
            return None;
        }
        if self.disagreement(project, words).is_some() {
            return None;
        }
        self.accepting_word(project, words)?;
        let (Decision::Owner { option } | Decision::PickItYourself { option }) = self.decision?;
        self.options.get(option)
    }

    /// What the record must say when its decision disagrees with the latest stack word, in one sentence.
    pub fn disagreement(&self, project: &str, words: &[OwnerWord]) -> Option<String> {
        let text = self.accepting_word(project, words)?.text.as_str();
        if let Some(option) = self.options.iter().position(|offered| offered.name == text) {
            return (self.decision != Some(Decision::Owner { option }))
                .then(|| format!("the owner chose {text}: write decision = {{ owner = {{ option = {option} }} }}"));
        }
        let picked = matches!(self.decision, Some(Decision::PickItYourself { .. }));
        (text == PICK_IT_YOURSELF && !picked).then(|| {
            "the owner said pick it yourself: write decision = { pick_it_yourself = { option = <your pick> } }".into()
        })
    }

    /// The latest stack word of the project, unless it is a no.
    fn accepting_word<'a>(&self, project: &str, words: &'a [OwnerWord]) -> Option<&'a OwnerWord> {
        let word = words.iter().rev().find(|word| {
            word.kind == WordKind::Stack && word.subject.project == project && word.subject.target == Self::target()
        })?;
        (word.verdict != Some(Verdict::No)).then_some(word)
    }

    /// All findings about the record.
    pub fn problems(&self) -> Vec<StackProblem> {
        let count = self.options.len();
        let mut found = Vec::new();
        if blank(&self.context) {
            found.push(StackProblem::MissingContext);
        }
        let least = if self.existing { 1 } else { 2 };
        if !(least..=3).contains(&count) {
            found.push(StackProblem::OptionCount);
        }
        for (index, option) in self.options.iter().enumerate() {
            if blank(&option.name) || blank(&option.comparison) {
                found.push(StackProblem::BlankOption(index));
            }
        }
        if self.recommended >= count {
            found.push(StackProblem::RecommendationOutside);
        }
        match self.decision {
            None => found.push(StackProblem::MissingDecision),
            Some(Decision::Owner { option } | Decision::PickItYourself { option }) if option >= count => {
                found.push(StackProblem::DecisionOutside);
            }
            Some(_) => {}
        }
        if blank(&self.consequences) {
            found.push(StackProblem::MissingConsequences);
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_word::Subject;

    fn word(kind: WordKind, project: &str, target: &str, verdict: Option<Verdict>) -> OwnerWord {
        OwnerWord {
            kind,
            text: "so be it".into(),
            subject: Subject {
                project: project.into(),
                target: target.into(),
            },
            at_ms: 1,
            verdict,
            reason: None,
            plan_change: None,
        }
    }

    fn stack_word(verdict: Option<Verdict>) -> OwnerWord {
        word(WordKind::Stack, "p", "stack", verdict)
    }

    fn said(text: &str) -> OwnerWord {
        OwnerWord {
            text: text.into(),
            ..stack_word(None)
        }
    }

    fn option(name: &str, comparison: &str) -> StackOption {
        StackOption {
            name: name.into(),
            comparison: comparison.into(),
        }
    }

    fn record() -> StackRecord {
        StackRecord {
            context: "a command line tool".into(),
            options: vec![option("Rust", "fast"), option("Go", "simple")],
            recommended: 0,
            consequences: "longer builds".into(),
            decision: Some(Decision::Owner { option: 1 }),
            existing: false,
        }
    }

    #[test]
    fn complete_record_with_two_or_three_options_has_no_problems() {
        let mut told = record();
        assert_eq!(told.problems(), []);
        told.options.push(option("C", "old"));
        assert_eq!(told.problems(), []);
    }

    #[test]
    fn each_problem_is_found() {
        use StackProblem as P;
        type Spoil = fn(&mut StackRecord);
        let cases: [(Spoil, StackProblem); 10] = [
            (|r| r.context = " ".into(), P::MissingContext),
            (
                |r| r.options.extend([option("C", "old"), option("Zig", "young")]),
                P::OptionCount,
            ),
            (
                |r| {
                    r.options.truncate(1);
                    r.decision = Some(Decision::Owner { option: 0 });
                },
                P::OptionCount,
            ),
            (|r| r.options[0].name = " ".into(), P::BlankOption(0)),
            (|r| r.options[1].comparison.clear(), P::BlankOption(1)),
            (|r| r.recommended = 2, P::RecommendationOutside),
            (|r| r.decision = None, P::MissingDecision),
            (|r| r.decision = Some(Decision::Owner { option: 2 }), P::DecisionOutside),
            (
                |r| r.decision = Some(Decision::PickItYourself { option: 2 }),
                P::DecisionOutside,
            ),
            (|r| r.consequences = "\n".into(), P::MissingConsequences),
        ];
        for (spoil, problem) in cases {
            let mut told = record();
            spoil(&mut told);
            assert_eq!(told.problems(), [problem]);
        }
    }

    #[test]
    fn both_decision_forms_round_trip() -> Result<(), serde_json::Error> {
        for decision in [Decision::Owner { option: 0 }, Decision::PickItYourself { option: 1 }] {
            let told = StackRecord {
                decision: Some(decision),
                ..record()
            };
            let json = serde_json::to_string(&told)?;
            assert_eq!(serde_json::from_str::<StackRecord>(&json)?, told);
        }
        Ok(())
    }

    #[test]
    fn complete_record_with_a_word_is_chosen_in_both_decision_forms() {
        assert_eq!(StackRecord::target(), "stack");
        for (decision, name) in [
            (Decision::Owner { option: 1 }, "Go"),
            (Decision::PickItYourself { option: 0 }, "Rust"),
        ] {
            let told = StackRecord {
                decision: Some(decision),
                ..record()
            };
            for verdict in [Some(Verdict::Yes), None] {
                let chosen = told.chosen("p", &[stack_word(verdict)]);
                assert_eq!(chosen.map(|o| o.name.as_str()), Some(name));
            }
        }
    }

    #[test]
    fn without_a_word_or_after_a_later_no_it_is_not_chosen() {
        let (yes, no) = (stack_word(Some(Verdict::Yes)), stack_word(Some(Verdict::No)));
        assert_eq!(record().chosen("p", &[]), None);
        assert_eq!(record().chosen("p", &[yes.clone(), no.clone()]), None);
        assert!(record().chosen("p", &[no, yes]).is_some());
    }

    #[test]
    fn a_word_of_another_kind_project_or_target_does_not_count() {
        for verdict in [Verdict::Yes, Verdict::No] {
            let others = [
                word(WordKind::View, "p", "stack", Some(verdict)),
                word(WordKind::Stack, "q", "stack", Some(verdict)),
                word(WordKind::Stack, "p", "other", Some(verdict)),
            ];
            for other in others {
                assert_eq!(record().chosen("p", std::slice::from_ref(&other)), None);
                let words = [stack_word(Some(Verdict::Yes)), other];
                assert!(record().chosen("p", &words).is_some());
            }
        }
    }

    #[test]
    fn a_record_with_a_problem_is_not_chosen() {
        let told = StackRecord {
            consequences: " ".into(),
            ..record()
        };
        assert_eq!(told.chosen("p", &[stack_word(Some(Verdict::Yes))]), None);
    }

    #[test]
    fn a_word_naming_an_option_needs_the_owners_decision_on_it() {
        let words = [said("Go")];
        assert_eq!(record().chosen("p", &words).map(|o| o.name.as_str()), Some("Go"));
        assert_eq!(record().disagreement("p", &words), None);
        for decision in [
            Some(Decision::Owner { option: 0 }),
            Some(Decision::PickItYourself { option: 1 }),
            None,
        ] {
            let told = StackRecord { decision, ..record() };
            assert_eq!(told.chosen("p", &words), None);
            assert_eq!(
                told.disagreement("p", &words).as_deref(),
                Some("the owner chose Go: write decision = { owner = { option = 1 } }")
            );
        }
    }

    #[test]
    fn pick_it_yourself_needs_a_pick_it_yourself_decision() {
        let words = [said("Pick it yourself")];
        let told = StackRecord {
            decision: Some(Decision::PickItYourself { option: 0 }),
            ..record()
        };
        assert_eq!(told.chosen("p", &words).map(|o| o.name.as_str()), Some("Rust"));
        assert_eq!(told.disagreement("p", &words), None);
        assert_eq!(record().chosen("p", &words), None);
        assert_eq!(
            record().disagreement("p", &words).as_deref(),
            Some("the owner said pick it yourself: write decision = { pick_it_yourself = { option = <your pick> } }")
        );
    }

    #[test]
    fn only_the_latest_word_that_is_not_a_no_can_disagree() {
        let plain = [said("Rust"), said("yes")];
        assert!(record().chosen("p", &plain).is_some());
        assert_eq!(record().disagreement("p", &plain), None);
        let refused = OwnerWord {
            verdict: Some(Verdict::No),
            ..said("Rust")
        };
        assert_eq!(record().disagreement("p", &[refused]), None);
        assert_eq!(record().disagreement("p", &[]), None);
    }
}
