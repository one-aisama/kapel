//! Types of the Merge and Environment sections of a project in the client link (R-107).

use serde::{Deserialize, Serialize};

/// A unit waiting in the merge queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueuedUnit {
    pub unit: String,
    pub since_ms: u64,
    pub blocked: Option<String>,
}

/// How a full run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FullRunState {
    Green,
    Red,
}

/// The full run that took a merged unit; no run number when an earlier green result was reused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TakenBy {
    pub state: FullRunState,
    pub run: Option<u64>,
}

/// A unit merged into the main branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergedUnit {
    pub unit: String,
    pub at_ms: u64,
    pub commit: Option<String>,
    pub full_run: Option<TakenBy>,
}

/// The Merge section: the queue, the merged units and the head that left the main branch red.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeSection {
    pub queue: Vec<QueuedUnit>,
    pub merged: Vec<MergedUnit>,
    pub red_head: Option<String>,
}

/// A connected document of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub name: String,
    pub path: String,
}

/// The Environment section: the system of a project with its rules and documents (R-084).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentSection {
    pub system: Option<String>,
    pub package_version: Option<String>,
    /// Why the systems cannot be read from the journal, when they cannot.
    pub systems_unreadable: Option<String>,
    pub rules: Vec<String>,
    pub documents: Vec<Document>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Page;

    #[test]
    fn merge_and_environment_pages_round_trip_through_one_json_line() -> Result<(), serde_json::Error> {
        let merge = MergeSection {
            queue: vec![QueuedUnit {
                unit: "U-1".to_string(),
                since_ms: 5,
                blocked: Some("a\nb".to_string()),
            }],
            merged: vec![MergedUnit {
                unit: "U-2".to_string(),
                at_ms: 9,
                commit: Some("c".to_string()),
                full_run: Some(TakenBy {
                    state: FullRunState::Red,
                    run: Some(3),
                }),
            }],
            red_head: Some("h".to_string()),
        };
        let environment = EnvironmentSection {
            system: Some("s".to_string()),
            package_version: Some("1".to_string()),
            systems_unreadable: Some("broken".to_string()),
            rules: vec!["a\nb".to_string()],
            documents: vec![Document {
                name: "n".to_string(),
                path: "docs/n.md".to_string(),
            }],
        };
        for page in [Page::ProjectMerge(merge), Page::ProjectEnvironment(environment)] {
            let line = serde_json::to_string(&page)?;
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(serde_json::from_str::<Page>(&line)?, page);
        }
        Ok(())
    }
}
