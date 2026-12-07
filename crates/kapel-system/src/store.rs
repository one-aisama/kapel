//! The system store: saves several systems by name, with every version and its writing session (R-011, R-012).

use std::collections::BTreeMap;
use std::fmt;

use kapel_env::change::Actor;
use kapel_env::class::Class;
use kapel_journal::Who;

use crate::change::record_owner_word;
use crate::record::{self, Author, SystemEvent};
use crate::system::{System, SystemError, check_counter};

/// One saved version of a system and the session that wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub system: System,
    pub session: String,
    /// Whether this version was made by returning the one before the broken one (R-096).
    pub restored: bool,
}

/// The system a copy was made from, at the version it had then (R-136).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub system: String,
    pub version: u32,
}

/// A stored system: the current version and all saved versions, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub(crate) system: System,
    pub(crate) history: Vec<Revision>,
    pub(crate) origin: Option<Origin>,
    pub(crate) archived: bool,
}

impl Entry {
    pub fn system(&self) -> &System {
        &self.system
    }

    pub fn history(&self) -> &[Revision] {
        &self.history
    }

    /// `None` for a created system.
    pub fn origin(&self) -> Option<&Origin> {
        self.origin.as_ref()
    }

    /// An archived system stays readable and can be copied (R-136).
    pub fn is_archived(&self) -> bool {
        self.archived
    }
}

/// Why the store refused a system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Invalid(SystemError),
    /// The name has surrounding whitespace.
    InvalidName(String),
    Duplicate(String),
    /// The journal record could not be built.
    Record(String),
    /// The element with this id is a security one that starts switched off (R-088).
    OwnerWordRequired(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(error) => error.fmt(f),
            Self::InvalidName(name) => write!(f, "the system name \"{name}\" has surrounding whitespace"),
            Self::Duplicate(name) => write!(f, "a system named {name} already exists"),
            Self::Record(reason) => write!(f, "the journal record could not be built: {reason}"),
            Self::OwnerWordRequired(id) => {
                write!(
                    f,
                    "only the owner may start with the security element {id} switched off"
                )
            }
        }
    }
}

/// All saved systems, each set up separately.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SystemStore {
    pub(crate) entries: BTreeMap<String, Entry>,
}

impl SystemStore {
    /// The center's `create_with`.
    pub fn create(&mut self, system: System, author: &Author) -> Result<SystemEvent, StoreError> {
        self.create_with(system, &Actor::Center, author)
    }

    /// Saves a new system and returns its journal record; on error the store is unchanged.
    /// A security guard, check or hook may start switched off only by the owner's word (R-088).
    pub fn create_with(&mut self, system: System, actor: &Actor, author: &Author) -> Result<SystemEvent, StoreError> {
        check_counters(&system).map_err(StoreError::Invalid)?;
        self.save_new(system, actor, author.who())
    }

    /// The body of `create_with`, shared with a copy, whose writer may be the owner (R-136),
    /// and with the shipped system, whose writer is the program (R-155). The caller checks the writer.
    pub(crate) fn save_new(&mut self, system: System, actor: &Actor, who: &Who) -> Result<SystemEvent, StoreError> {
        system.validate().map_err(StoreError::Invalid)?;
        if system.name.trim() != system.name {
            return Err(StoreError::InvalidName(system.name));
        }
        if self.entries.contains_key(&system.name) {
            return Err(StoreError::Duplicate(system.name));
        }
        if *actor == Actor::Center
            && let Some(id) = disabled_security(&system)
        {
            return Err(StoreError::OwnerWordRequired(id.into()));
        }
        let mut event = record::created_by(&system, who).map_err(|e| StoreError::Record(e.to_string()))?;
        record_owner_word(&mut event, actor);
        let revision = Revision {
            system: system.clone(),
            // Only the owner and the shipped record have no session.
            session: who.session.clone().unwrap_or_default(),
            restored: false,
        };
        let history = vec![revision];
        let name = system.name.clone();
        let entry = Entry {
            system,
            history,
            origin: None,
            archived: false,
        };
        self.entries.insert(name, entry);
        Ok(event)
    }

    pub fn get(&self, name: &str) -> Option<&Entry> {
        self.entries.get(name)
    }

    /// The names of all saved systems, sorted.
    pub fn names(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }
}

/// Checks every counter of content that is about to become current (R-090). Replay does not call it.
pub(crate) fn check_counters(system: &System) -> Result<(), SystemError> {
    system.counters.iter().try_for_each(check_counter)
}

/// The id of the first switched off security element or hook.
fn disabled_security(system: &System) -> Option<&str> {
    let elements = system.package.elements.iter().map(|e| (&e.id, e.class, e.enabled));
    let hooks = system.hooks.iter().map(|h| (&h.part.id, h.class, h.enabled));
    let mut all = elements.chain(hooks);
    let found = all.find(|(_, class, enabled)| *class == Class::Security && !enabled);
    found.map(|(id, _, _)| id.as_str())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::content::Part;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_model::{EnvValue, Role};

    pub(crate) fn author(session: &str) -> Author {
        Author::new(Who {
            role: Role::Center,
            session: Some(session.into()),
            env: Some(EnvValue::Value("stand-in".into())),
            model: None,
        })
        .unwrap()
    }

    fn part(id: &str) -> Part {
        Part {
            id: id.into(),
            description: "d".into(),
            location: "l".into(),
            body: "b".into(),
            roles: Vec::new(),
        }
    }

    pub(crate) fn system(name: &str) -> System {
        System {
            name: name.into(),
            logic: "build in steps".into(),
            steps: vec![part("plan"), part("build")],
            rules: vec![part("english")],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: vec![Element {
                    id: "secrets".into(),
                    kind: ElementKind::Guard,
                    class: Class::Security,
                    topic: Topic::Secrets,
                    enabled: true,
                    text: "no secrets".into(),
                }],
                docs: vec![],
            },
        }
    }

    #[test]
    fn created_system_appears_with_the_session_as_author() {
        let mut store = SystemStore::default();
        let event = store.create(system("web"), &author("s7")).unwrap();
        assert_eq!(&event.who, author("s7").who());
        assert_eq!(event.data["system"], "web");
        let entry = store.get("web").unwrap();
        assert_eq!(entry.system(), &system("web"));
        let revision = Revision {
            system: system("web"),
            session: "s7".into(),
            restored: false,
        };
        assert_eq!(entry.history(), [revision]);
    }

    #[test]
    fn two_systems_are_both_visible() {
        let mut store = SystemStore::default();
        store.create(system("web"), &author("s7")).unwrap();
        store.create(system("docs"), &author("s7")).unwrap();
        assert_eq!(store.names(), ["docs", "web"]);
        assert!(store.get("web").is_some() && store.get("docs").is_some());
    }

    #[test]
    fn store_errors_read_as_plain_words() {
        let cases = [
            (
                StoreError::Invalid(SystemError::BlankName),
                "the name of a system is blank",
            ),
            (
                StoreError::InvalidName("web ".into()),
                "the system name \"web \" has surrounding whitespace",
            ),
            (StoreError::Duplicate("web".into()), "a system named web already exists"),
            (
                StoreError::Record("bad value".into()),
                "the journal record could not be built: bad value",
            ),
            (
                StoreError::OwnerWordRequired("secrets".into()),
                "only the owner may start with the security element secrets switched off",
            ),
        ];
        for (error, text) in cases {
            assert_eq!(error.to_string(), text);
        }
    }

    #[test]
    fn refused_systems_leave_the_store_unchanged() {
        let mut store = SystemStore::default();
        store.create(system("web"), &author("s7")).unwrap();
        let before = store.get("web").cloned();
        let mut duplicate = system("web");
        duplicate.logic = "other".into();
        let cases = [
            (duplicate, StoreError::Duplicate("web".into())),
            (system(" "), StoreError::Invalid(SystemError::BlankName)),
            (system("web "), StoreError::InvalidName("web ".into())),
        ];
        for (refused, error) in cases {
            assert_eq!(store.create(refused, &author("s7")), Err(error));
            assert_eq!(store.names(), ["web"]);
            assert_eq!(store.get("web"), before.as_ref());
        }
    }
}
