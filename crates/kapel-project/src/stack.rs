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
}

/// One finding about a stack record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackProblem {
    MissingContext,
    /// There are not 2 or 3 options.
    OptionCount,
    /// The option has a blank name or a blank comparison.
    BlankOption(usize),
    RecommendationOutside,
    MissingDecision,
    DecisionOutside,
    MissingConsequences,
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

impl StackRecord {
    /// The subject target under which the owner's word on the stack is recorded.
    pub fn target() -> &'static str {
        "stack"
    }

    /// The chosen option: the record is complete and the latest stack word is not a no; `words` are in journal order.
    pub fn chosen(&self, project: &str, words: &[OwnerWord]) -> Option<&StackOption> {
        if !self.problems().is_empty() {
            return None;
        }
        let word = words.iter().rev().find(|word| {
            word.kind == WordKind::Stack && word.subject.project == project && word.subject.target == Self::target()
        })?;
        if word.verdict == Some(Verdict::No) {
            return None;
        }
        let (Decision::Owner { option } | Decision::PickItYourself { option }) = self.decision?;
        self.options.get(option)
    }

    /// All findings about the record.
    pub fn problems(&self) -> Vec<StackProblem> {
        let count = self.options.len();
        let mut found = Vec::new();
        if blank(&self.context) {
            found.push(StackProblem::MissingContext);
        }
        if !(2..=3).contains(&count) {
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
}
