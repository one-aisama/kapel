//! Sample data of the list of projects.

use super::Sample;
use crate::data::Refusal;
use crate::data::projects::{ProjectRow, ProjectState, ProjectsSource};
use crate::data::sessions::SessionState;

/// Name, system, whether the main branch is green.
const ROWS: [(&str, &str, bool); 3] = [
    ("shop-bot", "Standard build", true),
    ("crm-sync", "Quick fixes", true),
    ("kapel", "Standard build", false),
];

/// Sample state of the list of projects.
pub struct State {
    /// The projects; their sessions are counted when the list is read.
    pub projects: Vec<ProjectRow>,
}

impl Default for State {
    fn default() -> Self {
        let projects = ROWS.map(|(name, system, main_green)| ProjectRow {
            name: name.to_owned(),
            system: system.to_owned(),
            sessions: 0,
            main_green: Some(main_green),
            state: ProjectState::Active,
        });
        Self {
            projects: projects.to_vec(),
        }
    }
}

impl State {
    /// Adds a project that is being created.
    pub fn add_creating(&mut self, name: &str, system: &str) {
        self.projects.push(ProjectRow {
            name: name.to_owned(),
            system: system.to_owned(),
            sessions: 0,
            main_green: None,
            state: ProjectState::Creating,
        });
    }
}

impl ProjectsSource for Sample {
    fn add_existing(&mut self, _folder: &str, _device: &str, _connection: &str, _system: &str) -> Result<(), Refusal> {
        Ok(())
    }

    fn projects(&self) -> Vec<ProjectRow> {
        let mut rows = self.projects.projects.clone();
        for row in &mut rows {
            let of_project = self
                .sessions
                .sessions
                .iter()
                .filter(|s| s.project.as_ref() == Some(&row.name));
            row.sessions = of_project.filter(|s| s.state != SessionState::Done).count();
        }
        rows
    }

    fn archive_project(&mut self, name: &str) -> Result<(), Refusal> {
        let found = self.projects.projects.iter_mut().find(|p| p.name == name);
        let project = found.ok_or(Refusal::NotFound)?;
        if project.state == ProjectState::Archived {
            return Err(Refusal::Already);
        }
        project.state = ProjectState::Archived;
        Ok(())
    }

    fn return_project(&mut self, name: &str) -> Result<(), Refusal> {
        let found = self.projects.projects.iter_mut().find(|p| p.name == name);
        let project = found.ok_or(Refusal::NotFound)?;
        if project.state != ProjectState::Archived {
            return Err(Refusal::Already);
        }
        project.state = ProjectState::Active;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_match_the_sample_sessions() {
        let rows = Sample::default().projects();
        let counts: Vec<_> = rows
            .iter()
            .map(|p| (p.name.as_str(), p.sessions, p.main_green))
            .collect();
        assert_eq!(
            counts,
            [
                ("shop-bot", 7, Some(true)),
                ("crm-sync", 1, Some(true)),
                ("kapel", 2, Some(false))
            ]
        );
    }

    #[test]
    fn archive_changes_the_state_and_twice_is_already() {
        let mut sample = Sample::default();
        assert_eq!(sample.archive_project("crm-sync"), Ok(()));
        let states: Vec<_> = sample.projects().iter().map(|p| p.state).collect();
        let active = ProjectState::Active;
        assert_eq!(states, [active, ProjectState::Archived, active]);
        assert_eq!(sample.archive_project("crm-sync"), Err(Refusal::Already));
        assert_eq!(sample.archive_project("unknown"), Err(Refusal::NotFound));
    }

    #[test]
    fn an_archived_project_comes_back() {
        let mut sample = Sample::default();
        assert_eq!(sample.archive_project("crm-sync"), Ok(()));
        assert_eq!(sample.return_project("crm-sync"), Ok(()));
        assert_eq!(sample.projects()[1].state, ProjectState::Active);
        assert_eq!(sample.return_project("crm-sync"), Err(Refusal::Already));
        assert_eq!(sample.return_project("unknown"), Err(Refusal::NotFound));
    }
}
