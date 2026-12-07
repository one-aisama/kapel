//! The project description with its four parts and unclear marks (R-023).

use serde::{Deserialize, Serialize};

/// What the owner and the agent agreed the project is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Description {
    /// The task in brief.
    pub task: String,
    pub goal: String,
    pub in_scope: Vec<String>,
    pub out_of_scope: Vec<String>,
    pub scenarios: Vec<Scenario>,
    pub constraints: Vec<String>,
    /// What is marked as unclear instead of being guessed.
    pub unclear: Vec<Unclear>,
    /// The kinds of the project that pick its code rules; none for a small tool.
    #[serde(default)]
    pub kinds: Vec<String>,
}

/// The kind names a project may have; the code rules apply by them.
pub const KINDS: [&str; 4] = ["ui", "database", "api", "web"];

/// A scenario and the way to check it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scenario {
    pub text: String,
    pub check: String,
}

/// An "unclear" mark with the question that resolves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unclear {
    pub mark: String,
    pub question: String,
    pub options: Vec<String>,
}

/// One finding about a description; an index is a position in its list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    MissingTask,
    MissingGoal,
    /// What is in or what is not in is not said.
    MissingBoundaries,
    MissingScenarios,
    MissingConstraints,
    /// The scenario has a blank text or a blank check.
    ScenarioWithoutCheck(usize),
    /// The unclear entry has a blank mark or a blank question.
    UnclearWithoutQuestion(usize),
    /// The unclear entry does not have 2 or 3 non-blank options.
    UnclearOptionCount(usize),
    /// A kind name that is not one of `KINDS`.
    UnknownKind(String),
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

fn all_blank(texts: &[String]) -> bool {
    texts.iter().all(|text| blank(text))
}

impl Description {
    /// All findings; an unclear mark with its question and options is not one.
    pub fn problems(&self) -> Vec<Problem> {
        let parts = [
            (blank(&self.task), Problem::MissingTask),
            (blank(&self.goal), Problem::MissingGoal),
            (
                all_blank(&self.in_scope) || all_blank(&self.out_of_scope),
                Problem::MissingBoundaries,
            ),
            (self.scenarios.is_empty(), Problem::MissingScenarios),
            (all_blank(&self.constraints), Problem::MissingConstraints),
        ];
        let mut found: Vec<Problem> = parts
            .into_iter()
            .filter_map(|(missing, problem)| missing.then_some(problem))
            .collect();
        for (index, scenario) in self.scenarios.iter().enumerate() {
            if blank(&scenario.text) || blank(&scenario.check) {
                found.push(Problem::ScenarioWithoutCheck(index));
            }
        }
        for (index, unclear) in self.unclear.iter().enumerate() {
            if blank(&unclear.mark) || blank(&unclear.question) {
                found.push(Problem::UnclearWithoutQuestion(index));
            }
            let options = unclear.options.iter().filter(|option| !blank(option)).count();
            if !(2..=3).contains(&options) {
                found.push(Problem::UnclearOptionCount(index));
            }
        }
        let unknown = self.kinds.iter().filter(|kind| !KINDS.contains(&kind.as_str()));
        found.extend(unknown.map(|kind| Problem::UnknownKind(kind.clone())));
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Description {
        Description {
            task: "a todo list".into(),
            goal: "track tasks".into(),
            in_scope: vec!["adding tasks".into()],
            out_of_scope: vec!["sharing".into()],
            scenarios: vec![Scenario {
                text: "add a task".into(),
                check: "the task is listed".into(),
            }],
            constraints: vec!["works offline".into()],
            unclear: vec![Unclear {
                mark: "storage".into(),
                question: "where are tasks kept?".into(),
                options: vec!["a file".into(), "a database".into()],
            }],
            kinds: vec![],
        }
    }

    fn check(change: impl FnOnce(&mut Description), expected: &[Problem]) {
        let mut description = sample();
        change(&mut description);
        assert_eq!(description.problems(), expected);
    }

    #[test]
    fn complete_sample_has_no_problems() {
        check(|_| {}, &[]);
        check(
            |d| d.unclear.iter_mut().for_each(|u| u.options.push("memory".into())),
            &[],
        );
    }

    #[test]
    fn each_missing_part_is_reported() {
        check(|d| d.task = " ".into(), &[Problem::MissingTask]);
        check(|d| d.goal = String::new(), &[Problem::MissingGoal]);
        check(|d| d.in_scope.clear(), &[Problem::MissingBoundaries]);
        check(|d| d.out_of_scope = vec![" ".into()], &[Problem::MissingBoundaries]);
        check(|d| d.scenarios.clear(), &[Problem::MissingScenarios]);
        check(|d| d.constraints = vec!["\t".into()], &[Problem::MissingConstraints]);
    }

    #[test]
    fn an_unknown_kind_is_reported_with_its_name() {
        check(|d| d.kinds = vec!["ui".into(), "api".into()], &[]);
        check(
            |d| d.kinds = vec!["ui".into(), "gui".into()],
            &[Problem::UnknownKind("gui".into())],
        );
    }

    #[test]
    fn an_old_description_without_kinds_still_parses() -> Result<(), toml::de::Error> {
        let old = "task = \"t\"\ngoal = \"g\"\nin_scope = []\nout_of_scope = []\nscenarios = []\nconstraints = []\nunclear = []";
        assert!(toml::from_str::<Description>(old)?.kinds.is_empty());
        Ok(())
    }

    #[test]
    fn each_bad_entry_is_reported_with_its_index() {
        let scenario = [Problem::ScenarioWithoutCheck(0)];
        check(|d| d.scenarios[0].text = " ".into(), &scenario);
        check(|d| d.scenarios[0].check = " ".into(), &scenario);
        let unasked = [Problem::UnclearWithoutQuestion(0)];
        check(|d| d.unclear[0].mark = " ".into(), &unasked);
        check(|d| d.unclear[0].question = " ".into(), &unasked);
        let count = [Problem::UnclearOptionCount(0)];
        check(|d| d.unclear[0].options[1] = " ".into(), &count);
        check(|d| d.unclear[0].options = vec!["a".into(); 4], &count);
        let second = |d: &mut Description| {
            d.scenarios.extend(d.scenarios.clone());
            d.scenarios[1].check.clear();
        };
        check(second, &[Problem::ScenarioWithoutCheck(1)]);
    }

    #[test]
    fn two_problems_are_reported_together() {
        check(
            |d| {
                d.task.clear();
                d.constraints.clear();
            },
            &[Problem::MissingTask, Problem::MissingConstraints],
        );
    }

    #[test]
    fn json_round_trip() -> Result<(), serde_json::Error> {
        let json = serde_json::to_string(&sample())?;
        assert_eq!(serde_json::from_str::<Description>(&json)?, sample());
        Ok(())
    }
}
