//! The pages of the client link: what the core answers to each page query (R-120, R-125).

use serde::{Deserialize, Serialize};

use crate::{
    AttemptPage, ConnectionRecordRow, ConnectionRow, Conversation, CoveragePage, DeviceCheck, DeviceRow,
    EnvironmentSection, Folders, Health, Jobs, JournalPage, LimitRow, MergeSection, MetricLine, NewProjectChoices,
    NormsPage, Notification, Processes, ProjectInfo, ProjectRow, ProjectSessions, ProjectSettings, ProjectState,
    RunPage, SessionDefaults, SettingRow, Stall, Structure, SystemPage, SystemRow, VersionsPage,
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
    ProjectVersions(VersionsPage),
    ProjectCoverage(CoveragePage),
    ProjectLimits(Vec<LimitRow>),
    ProjectMerge(MergeSection),
    ProjectEnvironment(EnvironmentSection),
    ProjectAttempt(AttemptPage),
    ProjectRun(RunPage),
    Conversation(Conversation),
    Norms(NormsPage),
    Sessions(Vec<ProjectSessions>),
    Processes(Processes),
    Devices(Vec<DeviceRow>),
    DeviceCheck(DeviceCheck),
    Connections(Vec<ConnectionRow>),
    ConnectionRecords(Vec<ConnectionRecordRow>),
    Systems(Vec<SystemRow>),
    System(SystemPage),
    Notifications(Vec<Notification>),
    Settings(Vec<SettingRow>),
    NewProjectChoices(NewProjectChoices),
    NewSessionDefaults(SessionDefaults),
    Folders(Folders),
    Health(Health),
    Stall(Option<Stall>),
    Journal(JournalPage),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Ask, DeclaredGroup, HeldMerges, NotificationKind, SystemItem, SystemRecord, SystemSection, SystemVersion,
    };

    #[test]
    fn notifications_project_settings_system_norms_and_connection_records_pages_round_trip_through_one_json_line()
    -> Result<(), serde_json::Error> {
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
                descriptions: Vec::new(),
            }],
        };
        let settings = ProjectSettings {
            archived: false,
            networked: false,
            system: Some("s".to_string()),
            types_not_checked: Vec::new(),
            systems: vec!["s".to_string()],
            connections: vec![ConnectionRow {
                name: "c".to_string(),
                connected: true,
                projects: vec!["p".to_string()],
                open_sessions: 1,
                harness: "h".to_string(),
                device: "d".to_string(),
                login: "l".to_string(),
                model: String::new(),
                effort: String::new(),
            }],
        };
        let system = SystemPage {
            name: "s".to_string(),
            version: 2,
            archived: true,
            copied_from: Some("o".to_string()),
            projects: vec!["p".to_string()],
            sections: vec![SystemSection {
                title: "t".to_string(),
                items: vec![SystemItem {
                    id: "i".to_string(),
                    description: "a\nb".to_string(),
                    location: "l".to_string(),
                }],
            }],
            package_history: vec![SystemVersion {
                version: 1,
                session: "n".to_string(),
                location: "l".to_string(),
                description: "d".to_string(),
            }],
            history: vec![SystemRecord {
                seq: 3,
                session: None,
                what: "w".to_string(),
            }],
        };
        let norms = NormsPage {
            groups: vec![DeclaredGroup {
                name: "g".to_string(),
                rows: Vec::new(),
            }],
            norms: Vec::new(),
            group_clauses: Vec::new(),
        };
        let record = ConnectionRecordRow {
            name: "c".to_string(),
            harness: "h".to_string(),
            login: "l".to_string(),
            device: "d".to_string(),
            connected: true,
            primary: true,
            open_sessions: 2,
        };
        let check = DeviceCheck {
            os: "linux".to_string(),
            memory_mib: 1,
            processor: "x".to_string(),
            programs: vec!["git".to_string()],
        };
        let pages = [
            Page::DeviceCheck(check),
            Page::Notifications(vec![notification]),
            Page::ProjectSettings(settings),
            Page::System(system),
            Page::Norms(norms),
            Page::ConnectionRecords(vec![record]),
            Page::Stall(None),
            Page::Stall(Some(Stall {
                held: vec![HeldMerges {
                    project: "p".to_string(),
                    files: vec!["f".to_string()],
                }],
                waits_owner: 1,
                stuck: 2,
                waits_slot: 3,
                slot_reasons: Vec::new(),
            })),
        ];
        for page in pages {
            let line = serde_json::to_string(&page)?;
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(serde_json::from_str::<Page>(&line)?, page);
        }
        Ok(())
    }
}
