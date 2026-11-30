//! The stack choice record and its problems (R-029).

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
}
