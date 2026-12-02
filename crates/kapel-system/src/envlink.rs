//! Connected environments and their history, folded from the journal (R-138).

use std::collections::BTreeSet;
use std::fmt;

use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;

use crate::envuse::{InUse, OpenSession, RoleUse, check_disconnect};

/// Journal event kind: an environment was connected.
pub const ENVIRONMENT_CONNECTED: &str = "environment_connected";
/// Journal event kind: an environment was disconnected.
pub const ENVIRONMENT_DISCONNECTED: &str = "environment_disconnected";

/// What happened to the link of an environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    Connected,
    Disconnected,
}

/// The journal event of a connect or disconnect by the owner; the writer sets `seq`.
pub fn link_event(kind: LinkKind, environment: &str) -> Event {
    let kind = match kind {
        LinkKind::Connected => ENVIRONMENT_CONNECTED,
        LinkKind::Disconnected => ENVIRONMENT_DISCONNECTED,
    };
    Event {
        seq: 0,
        kind: kind.to_string(),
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
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(serde_json::json!({ "environment": environment })),
    }
}

/// One accepted connect or disconnect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkEntry {
    pub environment: String,
    pub kind: LinkKind,
    pub at_ms: u64,
}

/// Why a connect or disconnect is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    Blank,
    AlreadyConnected(String),
    NotConnected(String),
    InUse(InUse),
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blank => f.write_str("the environment name is blank"),
            Self::AlreadyConnected(name) => write!(f, "environment {name} is already connected"),
            Self::NotConnected(name) => write!(f, "environment {name} is not connected"),
            Self::InUse(held) => held.fmt(f),
        }
    }
}

impl std::error::Error for LinkError {}

/// Which environments are connected, and every accepted link change in journal order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Environments {
    connected: BTreeSet<String>,
    history: Vec<LinkEntry>,
}

impl Environments {
    /// Folds the journal; unnamed events and changes that change nothing are skipped.
    pub fn from_events(events: &[Recorded]) -> Self {
        let mut folded = Self::default();
        for recorded in events {
            let event = recorded.event();
            let kind = match event.kind.as_str() {
                ENVIRONMENT_CONNECTED => LinkKind::Connected,
                ENVIRONMENT_DISCONNECTED => LinkKind::Disconnected,
                _ => continue,
            };
            let name = event.data.as_ref().and_then(|data| data["environment"].as_str());
            let Some(name) = name.filter(|name| !name.trim().is_empty()) else {
                continue;
            };
            let changed = match kind {
                LinkKind::Connected => folded.connected.insert(name.to_string()),
                LinkKind::Disconnected => folded.connected.remove(name),
            };
            if changed {
                folded.history.push(LinkEntry {
                    environment: name.to_string(),
                    kind,
                    at_ms: recorded.at_ms(),
                });
            }
        }
        folded
    }

    pub fn is_connected(&self, name: &str) -> bool {
        self.connected.contains(name)
    }

    /// Names of the connected environments, sorted.
    pub fn connected(&self) -> Vec<&str> {
        self.connected.iter().map(String::as_str).collect()
    }

    /// The link changes of one environment in journal order.
    pub fn history_of(&self, name: &str) -> Vec<&LinkEntry> {
        self.history.iter().filter(|entry| entry.environment == name).collect()
    }

    pub fn can_connect(&self, name: &str) -> Result<(), LinkError> {
        if name.trim().is_empty() {
            return Err(LinkError::Blank);
        }
        if self.is_connected(name) {
            return Err(LinkError::AlreadyConnected(name.to_string()));
        }
        Ok(())
    }

    /// `open` holds only open sessions.
    pub fn can_disconnect(&self, name: &str, open: &[OpenSession], uses: &[RoleUse]) -> Result<(), LinkError> {
        if !self.is_connected(name) {
            return Err(LinkError::NotConnected(name.to_string()));
        }
        check_disconnect(name, open, uses).map_err(LinkError::InUse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use LinkKind::{Connected, Disconnected};

    /// Writes the events to a journal in a temporary folder and returns what it recorded.
    fn recorded(test: &str, events: Vec<Event>) -> Vec<Recorded> {
        let dir = std::env::temp_dir().join(format!("kapel-envlink-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut journal = kapel_journal::Journal::open(&dir.join("journal.jsonl")).unwrap();
        let written = events.into_iter().map(|event| journal.append(event).unwrap()).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        written
    }

    #[test]
    fn reconnect_keeps_history_and_skips_what_changes_nothing() {
        let mut unnamed = link_event(Connected, "x");
        unnamed.data = None;
        let links = [
            (Disconnected, "x"),
            (Connected, "x"),
            (Connected, "x"),
            (Connected, " "),
            (Disconnected, "x"),
            (Connected, "x"),
            (Connected, "a"),
        ];
        let mut events: Vec<Event> = links.iter().map(|&(kind, name)| link_event(kind, name)).collect();
        events.push(unnamed);
        let events = recorded("reconnect", events);
        let folded = Environments::from_events(&events);
        assert!(folded.is_connected("x"));
        assert_eq!(folded.connected(), ["a", "x"]);
        let history = folded.history_of("x");
        let kinds: Vec<LinkKind> = history.iter().map(|entry| entry.kind).collect();
        assert_eq!(kinds, [Connected, Disconnected, Connected]);
        let times: Vec<u64> = history.iter().map(|entry| entry.at_ms).collect();
        assert_eq!(times, [1, 4, 5].map(|i: usize| events[i].at_ms()));
        assert!(folded.history_of(" ").is_empty());
    }

    #[test]
    fn refusals() {
        let events = recorded("refusals", vec![link_event(Connected, "x")]);
        let folded = Environments::from_events(&events);
        assert_eq!(folded.can_connect(" "), Err(LinkError::Blank));
        assert_eq!(folded.can_connect("x"), Err(LinkError::AlreadyConnected("x".into())));
        assert_eq!(folded.can_connect("y"), Ok(()));
        let unknown = Err(LinkError::NotConnected("y".into()));
        assert_eq!(folded.can_disconnect("y", &[], &[]), unknown);
        let uses = [RoleUse {
            project: "p".into(),
            role: "executor".into(),
            environment: "x".into(),
            project_archived: false,
        }];
        let held = check_disconnect("x", &[], &uses).map_err(LinkError::InUse);
        assert!(matches!(held, Err(LinkError::InUse(_))));
        assert_eq!(folded.can_disconnect("x", &[], &uses), held);
        assert_eq!(folded.can_disconnect("x", &[], &[]), Ok(()));
    }

    #[test]
    fn refusal_texts_name_what_they_carry() {
        let events = recorded("texts", vec![link_event(Connected, "x")]);
        let folded = Environments::from_events(&events);
        let uses = [RoleUse {
            project: "p".into(),
            role: "executor".into(),
            environment: "x".into(),
            project_archived: false,
        }];
        let in_use = folded.can_disconnect("x", &[], &uses).unwrap_err();
        assert_eq!(
            in_use.to_string(),
            "environment x is in use; role executor of project p"
        );
        let blank = folded.can_connect(" ").unwrap_err();
        assert_eq!(blank.to_string(), "the environment name is blank");
        let already = folded.can_connect("x").unwrap_err();
        assert_eq!(already.to_string(), "environment x is already connected");
        let not_connected = folded.can_disconnect("y", &[], &[]).unwrap_err();
        assert_eq!(not_connected.to_string(), "environment y is not connected");
    }

    #[test]
    fn not_connected_is_refused_before_in_use() {
        let uses = [RoleUse {
            project: "p".into(),
            role: "executor".into(),
            environment: "y".into(),
            project_archived: false,
        }];
        assert!(check_disconnect("y", &[], &uses).is_err());
        let refused = Environments::default().can_disconnect("y", &[], &uses);
        assert_eq!(refused, Err(LinkError::NotConnected("y".into())));
    }
}
