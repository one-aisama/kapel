//! Page queries of the client link: what the TUI asks the core to show (R-120, R-125).

use serde::{Deserialize, Serialize};

use crate::DeviceDraft;

/// One page the TUI asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "query", rename_all = "snake_case")]
pub enum Query {
    Projects,
    ProjectState {
        project: String,
    },
    ProjectSessions {
        project: String,
    },
    ProjectStructure {
        project: String,
    },
    ProjectJobs {
        project: String,
    },
    ProjectInfo {
        project: String,
    },
    ProjectSettings {
        project: String,
    },
    ProjectMetrics {
        project: String,
    },
    ProjectVersions {
        project: String,
    },
    ProjectCoverage {
        project: String,
    },
    ProjectLimits {
        project: String,
    },
    ProjectMerge {
        project: String,
    },
    ProjectEnvironment {
        project: String,
    },
    ProjectAttempt {
        project: String,
        unit: String,
    },
    ProjectRun {
        project: String,
        run: String,
    },
    Conversation {
        session: String,
        before: Option<u64>,
        limit: u32,
    },
    Norms {
        project: String,
    },
    Sessions,
    /// The sessions outside Kapel of every project; asked only while a page shows them.
    OutsideSessions,
    Processes,
    Devices,
    /// Probes the device of the new device form; nothing is recorded (R-061).
    CheckDevice {
        draft: DeviceDraft,
    },
    Connections,
    ConnectionRecords {
        project: String,
    },
    Systems,
    System {
        name: String,
    },
    Notifications,
    Settings,
    NewProjectChoices,
    NewSessionDefaults {
        project: String,
    },
    Folders {
        device: String,
        path: String,
    },
    Health,
    Stall,
    Journal {
        project: Option<String>,
        unit: Option<String>,
        before_seq: Option<u64>,
    },
}

#[cfg(test)]
mod tests {
    use super::Query;
    use crate::DeviceDraft;

    #[test]
    fn every_query_round_trips_through_one_json_line() -> Result<(), serde_json::Error> {
        let project = || "p".to_string();
        let queries = [
            Query::Projects,
            Query::ProjectState { project: project() },
            Query::ProjectSessions { project: project() },
            Query::ProjectStructure { project: project() },
            Query::ProjectJobs { project: project() },
            Query::ProjectInfo { project: project() },
            Query::ProjectSettings { project: project() },
            Query::ProjectMetrics { project: project() },
            Query::ProjectVersions { project: project() },
            Query::ProjectCoverage { project: project() },
            Query::ProjectLimits { project: project() },
            Query::ProjectMerge { project: project() },
            Query::ProjectEnvironment { project: project() },
            Query::ProjectAttempt {
                project: project(),
                unit: "u".to_string(),
            },
            Query::ProjectRun {
                project: project(),
                run: "r".to_string(),
            },
            Query::Conversation {
                session: "1".to_string(),
                before: Some(4),
                limit: 2,
            },
            Query::Norms { project: project() },
            Query::Sessions,
            Query::OutsideSessions,
            Query::Processes,
            Query::Devices,
            Query::CheckDevice {
                draft: DeviceDraft {
                    name: "n".to_string(),
                    address: "a".to_string(),
                    user: "u".to_string(),
                    key_path: "k".to_string(),
                    work_folder: "w".to_string(),
                },
            },
            Query::Connections,
            Query::ConnectionRecords { project: project() },
            Query::Systems,
            Query::System { name: "s".to_string() },
            Query::Notifications,
            Query::Settings,
            Query::NewProjectChoices,
            Query::NewSessionDefaults { project: project() },
            Query::Folders {
                device: "d".to_string(),
                path: "a\nb".to_string(),
            },
            Query::Health,
            Query::Stall,
            Query::Journal {
                project: Some(project()),
                unit: None,
                before_seq: Some(7),
            },
        ];
        for query in queries {
            let line = serde_json::to_string(&query)?;
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(serde_json::from_str::<Query>(&line)?, query);
        }
        Ok(())
    }

    #[test]
    fn a_device_draft_with_a_key_is_refused() {
        let line = r#"{"query":"check_device","draft":{"name":"n","address":"a","user":"u","key_path":"k","work_folder":"w","key":"x"}}"#;
        assert!(serde_json::from_str::<Query>(line).is_err());
    }

    #[test]
    fn an_unknown_query_name_is_refused() {
        assert!(serde_json::from_str::<Query>(r#"{"query":"unknown"}"#).is_err());
    }
}
