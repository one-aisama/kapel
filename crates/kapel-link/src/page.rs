//! The pages of the client link: what the core answers to each page query (R-120, R-125).

use serde::{Deserialize, Serialize};

use crate::{
    ConnectionRow, DeviceRow, Folders, Health, Jobs, JournalPage, MetricLine, NewProjectChoices, Notification,
    Processes, ProjectInfo, ProjectRow, ProjectSessions, ProjectSettings, ProjectState, SettingRow, Structure,
    SystemRow,
};

/// The answer to a page query, one variant for each query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "page", content = "data", rename_all = "snake_case")]
pub enum Page {
    Projects(Vec<ProjectRow>),
    ProjectState(ProjectState),
    ProjectSessions(ProjectSessions),
    ProjectStructure(Structure),
    ProjectJobs(Jobs),
    ProjectInfo(ProjectInfo),
    ProjectSettings(ProjectSettings),
    ProjectMetrics(Vec<MetricLine>),
    Sessions(Vec<ProjectSessions>),
    Processes(Processes),
    Devices(Vec<DeviceRow>),
    Connections(Vec<ConnectionRow>),
    Systems(Vec<SystemRow>),
    Notifications(Vec<Notification>),
    Settings(Vec<SettingRow>),
    NewProjectChoices(NewProjectChoices),
    Folders(Folders),
    Health(Health),
    Journal(JournalPage),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ask, NotificationKind};

    #[test]
    fn notifications_and_project_settings_pages_round_trip_through_one_json_line() -> Result<(), serde_json::Error> {
        let notification = Notification {
            id: "i".to_string(),
            project: "p".to_string(),
            kind: NotificationKind::Question,
            title: "a\nb".to_string(),
            session: None,
            options: Vec::new(),
            recommended: None,
            questions: vec![Ask {
                question: "q".to_string(),
                options: vec!["o".to_string()],
                multi: true,
            }],
        };
        let settings = ProjectSettings {
            archived: false,
            system: Some("s".to_string()),
            systems: vec!["s".to_string()],
            connections: vec![ConnectionRow {
                name: "c".to_string(),
                connected: true,
                projects: vec!["p".to_string()],
                open_sessions: 1,
            }],
        };
        for page in [Page::Notifications(vec![notification]), Page::ProjectSettings(settings)] {
            let line = serde_json::to_string(&page)?;
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(serde_json::from_str::<Page>(&line)?, page);
        }
        Ok(())
    }
}
