//! Author and journal record of a system change: a session writes systems, not Kapel (R-011, R-012).

use std::fmt;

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

impl fmt::Display for AuthorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSession => f.write_str("the author has no session number"),
            Self::Role(role) => write!(f, "the {} cannot be the author of a system record", role.label()),
        }
    }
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

/// The author of a copy or an archive: a writing session or the owner (R-136).
#[derive(Debug, Clone, PartialEq)]
pub struct LifeAuthor(Who);

impl LifeAuthor {
    /// Accepts the owner, with no session needed; anyone else as `Author::new` does.
    pub fn new(who: Who) -> Result<Self, AuthorError> {
        if who.role == Role::Owner {
            return Ok(Self(who));
        }
        Author::new(who).map(|author| Self(author.0))
    }

    pub fn who(&self) -> &Who {
        &self.0
    }
}

impl From<&Author> for LifeAuthor {
    fn from(author: &Author) -> Self {
        Self(author.0.clone())
    }
}

impl From<&LifeAuthor> for LifeAuthor {
    fn from(author: &LifeAuthor) -> Self {
        author.clone()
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
    created_by(system, author.who())
}

/// `created` for a writer the caller has already checked.
pub(crate) fn created_by(system: &System, who: &Who) -> Result<SystemEvent, serde_json::Error> {
    Ok(SystemEvent {
        kind: "system_created".into(),
        who: who.clone(),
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
    fn author_errors_read_as_plain_words() {
        let cases = [
            (AuthorError::NoSession, "the author has no session number"),
            (
                AuthorError::Role(Role::Owner),
                "the owner cannot be the author of a system record",
            ),
            (
                AuthorError::Role(Role::Program),
                "the program cannot be the author of a system record",
            ),
        ];
        for (error, text) in cases {
            assert_eq!(error.to_string(), text);
        }
    }

    #[test]
    fn program_and_owner_are_refused() {
        for role in [Role::Program, Role::Owner] {
            assert_eq!(Author::new(who(role, Some("s7"))), Err(AuthorError::Role(role)));
        }
    }

    #[test]
    fn a_copy_or_archive_author_is_the_owner_or_a_session_never_the_program() {
        let owner = who(Role::Owner, None);
        assert_eq!(LifeAuthor::new(owner.clone()).unwrap().who(), &owner);
        let program = LifeAuthor::new(who(Role::Program, Some("s7")));
        assert_eq!(program, Err(AuthorError::Role(Role::Program)));
        let blank = LifeAuthor::new(who(Role::Center, None));
        assert_eq!(blank, Err(AuthorError::NoSession));
    }

    #[test]
    fn missing_and_blank_sessions_are_refused() {
        for session in [None, Some(""), Some("  ")] {
            assert_eq!(Author::new(who(Role::Center, session)), Err(AuthorError::NoSession));
        }
    }
}
