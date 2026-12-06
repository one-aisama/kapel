//! Types of the Attempt and Run pages of a project in the client link: steps, runs and tests (R-104).

use serde::{Deserialize, Serialize};

/// Where one step of an attempt stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Done,
    Current,
    Pending,
}

/// One step of an attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptStepRow {
    pub step: String,
    pub state: StepState,
    /// What the step came to, when it is known (an older message has none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

/// Where one test of a run stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestState {
    Pending,
    Running,
    Passed,
    Failed,
    NotRun,
}

/// One test and its state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestRow {
    pub name: String,
    pub state: TestState,
}

/// One run as the Attempt page lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRef {
    pub id: String,
    pub state: String,
    pub outcome: Option<String>,
}

/// The Attempt page of one unit: its steps, runs and tests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptPage {
    pub unit: String,
    pub attempt: Option<u32>,
    pub status: Option<String>,
    pub steps: Vec<AttemptStepRow>,
    pub runs: Vec<RunRef>,
    pub tests: Vec<TestRow>,
}

/// The Run page of one run: its tests and outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunPage {
    pub id: String,
    pub unit: Option<String>,
    pub attempt: Option<u32>,
    pub device: Option<String>,
    pub state: String,
    pub outcome: Option<String>,
    pub tests: Vec<TestRow>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Page;

    #[test]
    fn the_attempt_and_run_pages_round_trip_through_one_json_line() -> Result<(), serde_json::Error> {
        let text = || Some("a\nb".to_string());
        let states = [
            TestState::Pending,
            TestState::Running,
            TestState::Passed,
            TestState::Failed,
            TestState::NotRun,
        ];
        let tests: Vec<TestRow> = states
            .into_iter()
            .map(|state| TestRow {
                name: "t".to_string(),
                state,
            })
            .collect();
        let steps = [StepState::Done, StepState::Current, StepState::Pending];
        let attempt = AttemptPage {
            unit: "u".to_string(),
            attempt: Some(2),
            status: text(),
            steps: steps
                .into_iter()
                .map(|state| AttemptStepRow {
                    step: "s".to_string(),
                    state,
                    result: text(),
                })
                .collect(),
            runs: vec![RunRef {
                id: "r".to_string(),
                state: "s".to_string(),
                outcome: text(),
            }],
            tests: tests.clone(),
        };
        let run = RunPage {
            id: "r".to_string(),
            unit: text(),
            attempt: None,
            device: text(),
            state: "s".to_string(),
            outcome: None,
            tests,
        };
        for page in [Page::ProjectAttempt(attempt), Page::ProjectRun(run)] {
            let line = serde_json::to_string(&page)?;
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(serde_json::from_str::<Page>(&line)?, page);
        }
        Ok(())
    }

    #[test]
    fn a_step_row_without_a_result_still_reads() -> Result<(), serde_json::Error> {
        let row: AttemptStepRow = serde_json::from_str(r#"{"step":"s","state":"done"}"#)?;
        assert_eq!(row.result, None);
        assert!(!serde_json::to_string(&row)?.contains("result"));
        Ok(())
    }
}
