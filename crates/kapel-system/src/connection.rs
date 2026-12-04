//! Connections: one harness with one login on one device, and the list of them (R-140).

use std::fmt;

use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use serde::{Deserialize, Serialize};

/// Journal event kind: the owner added a connection.
pub const ADDED: &str = "connection_added";

/// The longest login accepted: a label fits, a token does not.
const MAX_LOGIN_CHARS: usize = 64;

/// One harness with one login on one device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub name: String,
    pub harness: String,
    /// Only the account label the owner gives, never a secret value.
    pub login: String,
    pub device: String,
}

/// Why a connection is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionError {
    /// The named field is blank.
    Empty(&'static str),
    LoginNotALabel,
    DuplicateName(String),
    /// Carries the name of the existing connection.
    SameConnection(String),
}

impl fmt::Display for ConnectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty(field) => write!(f, "the connection {field} is blank"),
            Self::LoginNotALabel => write!(
                f,
                "the login is not an account label: at most {MAX_LOGIN_CHARS} characters, no control characters"
            ),
            Self::DuplicateName(name) => write!(f, "a connection named {name} already exists"),
            Self::SameConnection(name) => {
                write!(f, "connection {name} already has this harness, login and device")
            }
        }
    }
}

impl std::error::Error for ConnectionError {}

impl Connection {
    /// Checks the fields of one connection on its own; any non-blank harness name is accepted.
    pub fn check(&self) -> Result<(), ConnectionError> {
        let fields = [
            ("name", &self.name),
            ("harness", &self.harness),
            ("login", &self.login),
            ("device", &self.device),
        ];
        if let Some((field, _)) = fields.iter().find(|(_, value)| value.trim().is_empty()) {
            return Err(ConnectionError::Empty(field));
        }
        if self.login.chars().count() > MAX_LOGIN_CHARS || self.login.chars().any(char::is_control) {
            return Err(ConnectionError::LoginNotALabel);
        }
        Ok(())
    }
}

/// The journal event of an added connection, by the owner; the writer sets `seq`.
pub fn added_event(c: &Connection) -> Event {
    Event {
        seq: 0,
        kind: ADDED.to_string(),
        project: "kapel".to_string(),
        who: Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        },
        unit: None,
        attempt: None,
        run: None,
        device: Some(c.device.clone()),
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        // A record of strings always serializes.
        data: serde_json::to_value(c).ok(),
    }
}

/// The connection a new core offers from its first start: the fields of the window's first Connect.
fn first() -> Connection {
    Connection {
        name: "claude_code".to_string(),
        harness: "claude_code".to_string(),
        login: "claude_code".to_string(),
        device: "local".to_string(),
    }
}

/// The journal event of the first connection, by the program; the writer sets `seq`.
pub fn first_event() -> Event {
    let mut event = added_event(&first());
    event.who.role = Role::Program;
    event
}

/// The connections of the owner and the first one, in order of addition.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Connections {
    list: Vec<Connection>,
}

impl Connections {
    /// Folds the journal; unreadable and refused additions are skipped, and so is every non-owner
    /// addition except the program's addition of the first connection.
    pub fn from_events(events: &[Recorded]) -> Self {
        let mut folded = Self::default();
        for event in events.iter().map(Recorded::event).filter(|event| event.kind == ADDED) {
            let Some(c) = event.data.as_ref().and_then(|data| Connection::deserialize(data).ok()) else {
                continue;
            };
            let role = event.who.role;
            if role == Role::Owner || (role == Role::Program && c == first()) {
                // A refused addition changes nothing.
                let _ = folded.add(c);
            }
        }
        folded
    }

    /// Adds a checked connection whose name and (harness, login, device) are both new.
    pub fn add(&mut self, c: Connection) -> Result<(), ConnectionError> {
        c.check()?;
        if self.get(&c.name).is_some() {
            return Err(ConnectionError::DuplicateName(c.name));
        }
        let same = |old: &&Connection| old.harness == c.harness && old.login == c.login && old.device == c.device;
        if let Some(old) = self.list.iter().find(same) {
            return Err(ConnectionError::SameConnection(old.name.clone()));
        }
        self.list.push(c);
        Ok(())
    }

    pub fn list(&self) -> &[Connection] {
        &self.list
    }

    pub fn get(&self, name: &str) -> Option<&Connection> {
        self.list.iter().find(|c| c.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ConnectionError::{DuplicateName, Empty, LoginNotALabel, SameConnection};

    fn connection([name, harness, login, device]: [&str; 4]) -> Connection {
        Connection {
            name: name.into(),
            harness: harness.into(),
            login: login.into(),
            device: device.into(),
        }
    }

    #[test]
    fn refusals_leave_the_list_unchanged() {
        let mut connections = Connections::default();
        assert_eq!(connections.add(connection(["a", "claude_code", "work", "d1"])), Ok(()));
        let before = connections.clone();
        let long = "x".repeat(MAX_LOGIN_CHARS + 1);
        let table = [
            ([" ", "h", "l", "d"], Empty("name"), "name is blank"),
            (["b", "", "l", "d"], Empty("harness"), "harness is blank"),
            (["b", "h", " ", "d"], Empty("login"), "login is blank"),
            (["b", "h", "l", "\t"], Empty("device"), "device is blank"),
            (["b", "h", &long, "d"], LoginNotALabel, "not an account label"),
            (["b", "h", "l\nm", "d"], LoginNotALabel, "not an account label"),
            (["a", "h", "l", "d"], DuplicateName("a".into()), "named a already"),
            (
                ["b", "claude_code", "work", "d1"],
                SameConnection("a".into()),
                "connection a already",
            ),
        ];
        for (fields, error, text) in table {
            assert!(error.to_string().contains(text), "{error}");
            assert_eq!(connections.add(connection(fields)), Err(error), "{fields:?}");
        }
        assert_eq!(connections, before);
        let longest = "é".repeat(MAX_LOGIN_CHARS);
        assert_eq!(connection(["b", "h", &longest, "d"]).check(), Ok(()));
    }

    #[test]
    fn connections_are_listed_in_order_of_addition() {
        let added = [
            ["c", "claude_code", "work", "d1"],
            ["a", "claude_code", "home", "d1"],
            ["b", "claude_code", "spare", "d1"],
            ["d", "other", "work", "d1"],
        ]
        .map(connection);
        let mut connections = Connections::default();
        for c in &added {
            assert_eq!(connections.add(c.clone()), Ok(()));
        }
        assert_eq!(connections.list(), added);
        assert_eq!(connections.get("b"), Some(&added[2]));
        assert_eq!(connections.get("e"), None);
    }

    /// Writes the events to a journal in a temporary folder and reads the file back.
    fn journaled(test: &str, events: Vec<Event>) -> Vec<Recorded> {
        let dir = std::env::temp_dir().join(format!("kapel-connection-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("journal.jsonl");
        let mut journal = kapel_journal::Journal::open(&path).unwrap();
        for event in events {
            journal.append(event).unwrap();
        }
        let read = kapel_journal::read_all(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        read.events
    }

    #[test]
    fn the_folded_list_equals_what_was_added() {
        let added = [
            ["c", "claude_code", "work", "d1"],
            ["a", "claude_code", "home", "d2"],
            ["b", "other", "work", "d1"],
        ]
        .map(connection);
        let events = journaled("added", added.iter().map(added_event).collect());
        assert_eq!(Connections::from_events(&events).list(), added);
        let first = events[0].event();
        assert_eq!((first.kind.as_str(), first.who.role), (ADDED, Role::Owner));
        assert_eq!(first.device.as_deref(), Some("d1"));
    }

    #[test]
    fn the_fold_skips_what_it_cannot_accept() {
        let event = |name: &str, login: &str| added_event(&connection([name, "h", login, "d"]));
        let mut other_kind = event("k", "l1");
        other_kind.kind = "other".into();
        let mut not_owner = event("n", "l2");
        not_owner.who.role = Role::Executor;
        let mut no_data = event("m", "l3");
        no_data.data = None;
        let mut broken = event("x", "l4");
        broken.data = Some(serde_json::json!({ "name": "x" }));
        let events = vec![
            event("a", "work"),
            other_kind,
            not_owner,
            no_data,
            broken,
            event("a", "home"),
            event("s", "work"),
            event(" ", "l5"),
            event("b", "spare"),
        ];
        let folded = Connections::from_events(&journaled("skipped", events));
        let kept = [["a", "h", "work", "d"], ["b", "h", "spare", "d"]].map(connection);
        assert_eq!(folded.list(), kept);
    }

    #[test]
    fn the_fold_lists_the_first_connection_of_the_program() {
        let events = journaled("first", vec![first_event()]);
        let expected = connection(["claude_code", "claude_code", "claude_code", "local"]);
        assert_eq!(Connections::from_events(&events).list(), [expected]);
        let first = events[0].event();
        assert_eq!((first.kind.as_str(), first.who.role), (ADDED, Role::Program));
        assert_eq!(first.device.as_deref(), Some("local"));
    }

    #[test]
    fn the_fold_skips_any_other_addition_of_the_program() {
        let others = [
            ["other", "claude_code", "claude_code", "local"],
            ["claude_code", "other", "claude_code", "local"],
            ["claude_code", "claude_code", "other", "local"],
            ["claude_code", "claude_code", "claude_code", "other"],
        ];
        let events = others.map(|fields| {
            let mut event = added_event(&connection(fields));
            event.who.role = Role::Program;
            event
        });
        let folded = Connections::from_events(&journaled("program", events.to_vec()));
        assert_eq!(folded.list(), []);
    }

    #[test]
    fn one_login_on_two_devices_is_two_connections() {
        let mut connections = Connections::default();
        for fields in [["a", "claude_code", "work", "d1"], ["b", "claude_code", "work", "d2"]] {
            assert_eq!(connections.add(connection(fields)), Ok(()));
        }
        assert_eq!(connections.list().len(), 2);
    }
}
