//! Data and actions of the harness (R-125).

use crate::data::Refusal;
use crate::data::card::LinkState;
use kapel_link::ConnectionRecordRow;

/// One connected account of a harness (R-140).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HarnessLink {
    pub id: String,
    /// The name of the harness.
    pub harness: String,
    pub account: String,
    pub model: String,
    pub effort: String,
    pub state: LinkState,
    pub version: String,
    /// The names of the devices it is installed on, the first one first.
    pub devices: Vec<String>,
    /// The names of the projects that use it.
    pub projects: Vec<String>,
}

impl HarnessLink {
    /// Harness and account; the harness alone when the account is empty.
    pub fn label(&self) -> String {
        if self.account.is_empty() {
            return self.harness.clone();
        }
        format!("{} · {}", self.harness, self.account)
    }

    /// The device it is installed on first: the default device of a new project.
    pub fn home_device(&self) -> Option<&str> {
        self.devices.first().map(String::as_str)
    }
}

/// What the harness reads and does.
pub trait HarnessSource {
    /// All connections the source knows.
    fn links(&self) -> Vec<HarnessLink> {
        Vec::new()
    }

    /// The connection records of the project, the primary one marked; empty when it lists none (R-140).
    fn connection_records(&self, _project: &str) -> Vec<ConnectionRecordRow> {
        Vec::new()
    }

    /// The names of the harnesses that can be connected.
    fn harness_kinds(&self) -> Vec<String> {
        Vec::new()
    }

    /// Connects one more account of the harness with this name; an empty label leaves the naming to the source;
    /// a login folder that is not blank is recorded with the connection.
    fn connect_harness(&mut self, _kind: &str, _account: &str, _dir: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Disconnects the connection with this id.
    fn disconnect(&mut self, _id: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Each capability of the connection by name, and whether it has it.
    fn capabilities(&self, _id: &str) -> Vec<(String, bool)> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_and_home_device() {
        let mut link = HarnessLink {
            id: "main".to_owned(),
            harness: "Claude Code".to_owned(),
            account: "work".to_owned(),
            model: "opus".to_owned(),
            effort: "high".to_owned(),
            state: LinkState::Connected,
            version: "1.0".to_owned(),
            devices: vec!["builder".to_owned(), "laptop".to_owned()],
            projects: Vec::new(),
        };
        assert_eq!(link.label(), "Claude Code · work");
        assert_eq!(link.home_device(), Some("builder"));
        link.devices.clear();
        assert_eq!(link.home_device(), None);
        link.account.clear();
        assert_eq!(link.label(), "Claude Code");
    }
}
