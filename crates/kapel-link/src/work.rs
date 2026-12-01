//! Types of the structure and jobs pages of the client link (R-127, R-122).

use serde::{Deserialize, Serialize};

/// The state of a section, derived from its works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartState {
    Idle,
    Waiting,
    InProgress,
}

/// A work waiting or in progress.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Work {
    pub id: String,
    pub title: String,
    pub status: String,
}

/// A part of the project structure with its sub-parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub name: String,
    pub state: PartState,
    pub works: Vec<Work>,
    pub parts: Vec<Part>,
}

/// An entry of the journal of finished works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinishedWork {
    pub name: String,
    pub at_ms: u64,
}

/// The Structure tab of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Structure {
    pub parts: Vec<Part>,
    pub finished: Vec<FinishedWork>,
}

/// What a job does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Run,
    Merge,
}

/// The state of an active job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Waiting,
}

/// How a finished job ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobOutcome {
    Done,
    Failed,
    NoResult,
}

/// A running or waiting job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub project: String,
    pub id: String,
    pub unit: Option<String>,
    pub kind: JobKind,
    pub state: JobState,
    pub device: Option<String>,
    pub since_ms: u64,
}

/// An entry of the journal of finished jobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinishedJob {
    pub project: String,
    pub id: String,
    pub unit: Option<String>,
    pub kind: JobKind,
    pub outcome: JobOutcome,
    pub at_ms: u64,
}

/// The Jobs tab of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Jobs {
    pub active: Vec<Job>,
    pub journal: Vec<FinishedJob>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nested_structure_and_jobs_round_trip_through_one_json_line() -> Result<(), serde_json::Error> {
        let sub_part = Part {
            name: "sub".to_string(),
            state: PartState::InProgress,
            works: vec![Work {
                id: "w".to_string(),
                title: "a\nb".to_string(),
                status: "s".to_string(),
            }],
            parts: Vec::new(),
        };
        let structure = Structure {
            parts: vec![Part {
                name: "top".to_string(),
                state: PartState::Waiting,
                works: Vec::new(),
                parts: vec![sub_part],
            }],
            finished: vec![FinishedWork {
                name: "f".to_string(),
                at_ms: 1,
            }],
        };
        let line = serde_json::to_string(&structure)?;
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Structure>(&line)?, structure);

        let jobs = Jobs {
            active: vec![Job {
                project: "p".to_string(),
                id: "j".to_string(),
                unit: Some("u".to_string()),
                kind: JobKind::Run,
                state: JobState::Running,
                device: None,
                since_ms: 5,
            }],
            journal: vec![FinishedJob {
                project: "p".to_string(),
                id: "k".to_string(),
                unit: None,
                kind: JobKind::Merge,
                outcome: JobOutcome::NoResult,
                at_ms: 6,
            }],
        };
        let line = serde_json::to_string(&jobs)?;
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Jobs>(&line)?, jobs);
        Ok(())
    }
}
