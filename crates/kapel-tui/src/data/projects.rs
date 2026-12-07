//! Data and actions of the list of projects (R-125).

use crate::data::Refusal;

/// Where a project stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProjectState {
    Active,
    Creating,
    Archived,
}

/// One row of the list of projects.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ProjectRow {
    pub name: String,
    pub system: String,
    /// The number of live sessions.
    pub sessions: usize,
    /// Whether the main branch is green; `None` when the source does not know.
    pub main_green: Option<bool>,
    pub state: ProjectState,
}

/// What the list of projects reads and does.
pub trait ProjectsSource {
    /// All projects the source knows.
    fn projects(&self) -> Vec<ProjectRow> {
        Vec::new()
    }

    /// Registers the project that the folder of the device already holds (R-142).
    fn add_existing(&mut self, _folder: &str, _device: &str, _connection: &str, _system: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Moves the project with this name to the archive.
    fn archive_project(&mut self, _name: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Returns the archived project with this name from the archive.
    fn return_project(&mut self, _name: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }
}
