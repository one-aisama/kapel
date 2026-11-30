//! Author and journal record of a system change: a session writes systems, not Kapel (R-011, R-012).

use kapel_journal::Who;
use kapel_model::Role;
use serde_json::{Value, json};

use crate::system::System;

/// The session of a connected environment that wrote a system.
#[derive(Debug, Clone, PartialEq)]
pub struct Author(Who);

/// Why someone cannot be the author of a system record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorError {
    NoSession,
    /// Kapel itself and the owner do not write through this record.
    Role(Role),
}

impl Author {
    /// Refuses a missing or blank session number and the roles `Program` and `Owner`.
    pub fn new(who: Who) -> Result<Self, AuthorError> {
        if matches!(who.role, Role::Program | Role::Owner) {
            return Err(AuthorError::Role(who.role));
        }
        match &who.session {
            Some(session) if !session.trim().is_empty() => Ok(Self(who)),
            _ => Err(AuthorError::NoSession),
        }
    }

    pub fn who(&self) -> &Who {
        &self.0
    }
}

/// A journal event draft; the wiring adds the number, time and project later.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemEvent {
    pub kind: String,
    pub who: Who,
    pub package_version: String,
    pub data: Value,
}

impl SystemEvent {
    /// The journal event with its number and project; the journal adds the time on write.
    pub fn into_event(self, seq: u64, project: &str) -> kapel_journal::Event {
        kapel_journal::Event {
            seq,
            kind: self.kind,
            project: project.into(),
            who: self.who,
            unit: None,
            attempt: None,
            run: None,
            device: None,
            commit: None,
            package_version: Some(self.package_version),
            outcome: None,
            cause: None,
            data: Some(self.data),
        }
    }
}

/// The record of a newly created system, carrying its whole content.
pub fn created(system: &System, author: &Author) -> Result<SystemEvent, serde_json::Error> {
    Ok(SystemEvent {
        kind: "system_created".into(),
        who: author.who().clone(),
        package_version: system.version().0.to_string(),
        data: json!({"system": system.name, "content": serde_json::to_value(system)?}),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::package::{Package, Version};

    fn who(role: Role, session: Option<&str>) -> Who {
        Who {
            role,
            session: session.map(Into::into),
            env: None,
            model: None,
        }
    }

    #[test]
    fn session_author_is_kept_in_the_event_with_the_whole_system() {
        let system = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(3),
                elements: vec![],
                docs: vec![],
            },
        };
        for role in [Role::Center, Role::Executor, Role::Reviewer] {
            let session = who(role, Some("s7"));
            let author = Author::new(session.clone()).unwrap();
            assert_eq!(author.who(), &session);
            let event = created(&system, &author).unwrap();
            assert_eq!(event.kind, "system_created");
            assert_eq!(event.who, session);
            assert_eq!(event.package_version, "3");
            assert_eq!(event.data["system"], "web");
            let content: System = serde_json::from_value(event.data["content"].clone()).unwrap();
            assert_eq!(content, system);
        }
    }

    #[test]
    fn program_and_owner_are_refused() {
        for role in [Role::Program, Role::Owner] {
            assert_eq!(Author::new(who(role, Some("s7"))), Err(AuthorError::Role(role)));
        }
    }

    #[test]
    fn missing_and_blank_sessions_are_refused() {
        for session in [None, Some(""), Some("  ")] {
            assert_eq!(Author::new(who(Role::Center, session)), Err(AuthorError::NoSession));
        }
    }
}
