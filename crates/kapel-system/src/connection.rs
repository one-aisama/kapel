//! Connections: one harness with one login on one device, and the list of them (R-140).

use std::fmt;

use serde::{Deserialize, Serialize};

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

/// The connections of the owner, in order of addition.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Connections {
    list: Vec<Connection>,
}

impl Connections {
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

    #[test]
    fn one_login_on_two_devices_is_two_connections() {
        let mut connections = Connections::default();
        for fields in [["a", "claude_code", "work", "d1"], ["b", "claude_code", "work", "d2"]] {
            assert_eq!(connections.add(connection(fields)), Ok(()));
        }
        assert_eq!(connections.list().len(), 2);
    }
}
