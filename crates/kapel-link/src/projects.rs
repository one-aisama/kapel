//! Types of the project and session pages of the client link (R-126, R-127, R-139).

use serde::{Deserialize, Serialize};

/// One row of the list of projects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectRow {
    pub name: String,
    pub number: u32,
    pub system: Option<String>,
    pub archived: bool,
    pub active_sessions: u32,
    pub needs_owner: u32,
    pub running_units: u32,
}

/// The state of a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    NeedsOwner,
    Working,
    Waiting,
    Finished,
}

/// The context a session has used out of the available one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextUse {
    pub used: u64,
    pub available: u64,
}

/// The details of a session, from its record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionDetails {
    pub device: String,
    pub folder: String,
    pub model: String,
    pub effort: String,
    pub role: String,
    pub permissions: String,
    pub parent: Option<String>,
}

/// An active session with its sub-sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionNode {
    pub number: String,
    pub name: String,
    pub state: SessionState,
    /// `None` means no data (R-131).
    pub context: Option<ContextUse>,
    pub age_ms: u64,
    pub notification: Option<String>,
    pub children: Vec<SessionNode>,
    pub details: SessionDetails,
}

/// One entry of the journal of finished sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinishedSession {
    pub number: String,
    pub name: String,
    pub at_ms: u64,
    pub details: SessionDetails,
    /// How the session ended: finished, error or dropped.
    pub ended: String,
}

/// The sessions of one project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSessions {
    pub project: String,
    pub active: Vec<SessionNode>,
    pub finished: Vec<FinishedSession>,
    /// Sessions from outside Kapel, shown apart.
    pub outside: Vec<String>,
}

/// Token use of one model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelTokens {
    pub model: String,
    pub tokens: Option<u64>,
}

/// The number of units in one status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusCount {
    pub status: String,
    pub count: u32,
}

/// The State tab of a project card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectState {
    pub sessions: Vec<SessionNode>,
    pub tokens: Vec<ModelTokens>,
    pub units: Vec<StatusCount>,
}

/// The folder of a project on one device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceFolder {
    pub device: String,
    pub folder: String,
}

/// The state of a usage limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub status: String,
    pub resets_at: Option<u64>,
}

/// A file of a project and the number of commits that changed it (R-111).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HotSpot {
    pub path: String,
    pub changes: u32,
}

/// The Information tab of a project card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectInfo {
    pub folders: Vec<DeviceFolder>,
    pub repository: Option<String>,
    pub center_models: Vec<String>,
    pub tokens: Vec<ModelTokens>,
    pub limit: Option<Limit>,
    /// The latest hot spots; empty when none were found.
    #[serde(default)]
    pub hot_spots: Vec<HotSpot>,
}

#[cfg(test)]
mod tests {
    use super::{ModelTokens, ProjectInfo, ProjectState, SessionDetails, SessionNode, SessionState, StatusCount};

    #[test]
    fn a_project_state_with_a_session_tree_round_trips_through_one_json_line() -> Result<(), serde_json::Error> {
        let node = |number: &str, children| SessionNode {
            number: number.to_string(),
            name: "n".to_string(),
            state: SessionState::NeedsOwner,
            context: None,
            age_ms: 5,
            notification: Some("a\nb".to_string()),
            children,
            details: SessionDetails {
                device: "d".to_string(),
                folder: "f".to_string(),
                model: "m".to_string(),
                effort: "e".to_string(),
                role: "r".to_string(),
                permissions: "p".to_string(),
                parent: None,
            },
        };
        let state = ProjectState {
            sessions: vec![node("1", vec![node("1.1", Vec::new())])],
            tokens: vec![ModelTokens {
                model: "m".to_string(),
                tokens: None,
            }],
            units: vec![StatusCount {
                status: "done".to_string(),
                count: 2,
            }],
        };
        let line = serde_json::to_string(&state)?;
        assert!(!line.contains('\n'), "{line}");
        let back = serde_json::from_str::<ProjectState>(&line)?;
        assert_eq!(back, state);
        assert!(back.sessions[0].children[0].context.is_none());
        Ok(())
    }

    #[test]
    fn a_project_info_without_hot_spots_still_reads() -> Result<(), serde_json::Error> {
        let line = r#"{"folders":[],"repository":null,"center_models":[],"tokens":[],"limit":null}"#;
        assert!(serde_json::from_str::<ProjectInfo>(line)?.hot_spots.is_empty());
        Ok(())
    }
}
