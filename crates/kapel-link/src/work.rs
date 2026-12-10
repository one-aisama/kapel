//! Types of the structure, jobs and processes pages of the client link (R-120, R-127, R-122).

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
    /// The owner's latest override of the plan item of this work (R-045).
    #[serde(default)]
    pub word: Option<String>,
    /// The reason of the latest wait for a slot of this work, when it waits for one.
    #[serde(default)]
    pub wait: Option<String>,
}

/// A part of the project structure with its sub-parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub name: String,
    /// The item of this part carries the owner's view (R-045).
    #[serde(default)]
    pub view: bool,
    pub state: PartState,
    pub works: Vec<Work>,
    pub parts: Vec<Part>,
}

/// An entry of the journal of finished works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinishedWork {
    /// The unit id of the finished work.
    pub unit: String,
    pub name: String,
    pub at_ms: u64,
    /// "merged" or "done" for a unit; "removed" or "postponed" for an item.
    pub outcome: String,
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
    /// Why a waiting run waits; absent when no reason is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<String>,
    /// The session that started the run; absent when not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The id of the row this one belongs to; a merge gate run names its merge queue row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub under: Option<String>,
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

/// A machine on the Processes page; a figure that is not known is absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    pub name: String,
    pub state: String,
    pub busy: Option<u32>,
    pub places: Option<u32>,
    pub memory_used_mb: Option<u64>,
    pub memory_total_mb: Option<u64>,
    pub cpu_percent: Option<u32>,
}

/// The Processes page: the machines and the jobs of all projects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Processes {
    pub machines: Vec<Machine>,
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
            view: true,
            state: PartState::InProgress,
            works: vec![Work {
                id: "w".to_string(),
                title: "a\nb".to_string(),
                status: "s".to_string(),
                word: Some("o".to_string()),
                wait: None,
            }],
            parts: Vec::new(),
        };
        let structure = Structure {
            parts: vec![Part {
                name: "top".to_string(),
                view: false,
                state: PartState::Waiting,
                works: Vec::new(),
                parts: vec![sub_part],
            }],
            finished: vec![FinishedWork {
                unit: "U-9".to_string(),
                name: "f".to_string(),
                at_ms: 1,
                outcome: "merged".to_string(),
            }],
        };
        let line = serde_json::to_string(&structure)?;
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Structure>(&line)?, structure);
        assert!(line.contains(r#""unit":"U-9""#), "{line}");

        let jobs = Jobs {
            active: vec![Job {
                project: "p".to_string(),
                id: "j".to_string(),
                unit: Some("u".to_string()),
                kind: JobKind::Run,
                state: JobState::Running,
                device: None,
                since_ms: 5,
                waits: None,
                session: None,
                under: None,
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

    #[test]
    fn an_old_part_without_the_view_mark_still_decodes() -> Result<(), serde_json::Error> {
        let line = r#"{"name":"n","state":"idle","works":[],"parts":[]}"#;
        assert!(!serde_json::from_str::<Part>(line)?.view);
        Ok(())
    }

    #[test]
    fn processes_with_a_machine_without_figures_round_trip_through_one_json_line() -> Result<(), serde_json::Error> {
        let processes = Processes {
            machines: vec![Machine {
                name: "m".to_string(),
                state: "s".to_string(),
                busy: None,
                places: None,
                memory_used_mb: None,
                memory_total_mb: None,
                cpu_percent: None,
            }],
            active: Vec::new(),
            journal: Vec::new(),
        };
        let line = serde_json::to_string(&processes)?;
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Processes>(&line)?, processes);
        Ok(())
    }
}
