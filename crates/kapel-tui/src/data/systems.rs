//! Data and actions of the Systems page (R-125).

use kapel_link::{SystemItem, SystemVersion};

use crate::data::Refusal;

/// A system of work that projects are built by.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SystemInfo {
    pub name: String,
    pub description: String,
    pub archived: bool,
    /// The names of the projects built by it.
    pub used_by: Vec<String>,
    /// The parts of the system: title and elements.
    pub parts: Vec<(String, Vec<SystemItem>)>,
    /// The versions of the package, the newest first.
    pub packages: Vec<SystemVersion>,
    /// The changes of the system: when and what.
    pub history: Vec<(String, String)>,
    /// The ids of the sessions that work on the system.
    pub sessions: Vec<String>,
    /// Whether a security request of the system waits for an answer.
    pub pending_security: bool,
}

/// What the Systems page reads and does.
pub trait SystemsSource {
    /// All systems the source knows.
    fn systems(&self) -> Vec<SystemInfo> {
        Vec::new()
    }

    /// Makes a copy of the system with this name.
    fn copy_system(&mut self, _name: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Moves the system with this name to the archive; a system that projects
    /// are built by is refused with [`Refusal::UsedBy`] and their names.
    fn archive_system(&mut self, _name: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Starts a session that changes the system with this name, or creates a
    /// new system when there is no name. Returns the id of the session.
    fn start_system_session(&mut self, _name: Option<&str>) -> Result<String, Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Sets the model of a role of the system; `why` is the owner's reason.
    fn set_role_model(&mut self, _system: &str, _role: &str, _model: &str, _why: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Sets what the system does at the usage threshold: `stop` or `hand_over`.
    fn set_usage_action(&mut self, _system: &str, _action: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Empty;
    impl SystemsSource for Empty {}

    #[test]
    fn defaults_are_empty_or_unavailable() {
        let mut source = Empty;
        assert!(source.systems().is_empty());
        assert_eq!(source.copy_system("review-flow"), Err(Refusal::Unavailable));
        assert_eq!(source.archive_system("review-flow"), Err(Refusal::Unavailable));
        assert_eq!(
            source.start_system_session(Some("review-flow")),
            Err(Refusal::Unavailable)
        );
        assert_eq!(source.start_system_session(None), Err(Refusal::Unavailable));
        assert_eq!(
            source.set_role_model("s", "runner", "m", "why"),
            Err(Refusal::Unavailable)
        );
        assert_eq!(source.set_usage_action("s", "stop"), Err(Refusal::Unavailable));
    }
}
