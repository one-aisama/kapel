//! Changing one system without changing the others, with a journal record per change (R-012).

use kapel_env::package::Version;
use serde_json::json;

use crate::edit::{self, Edit, EditError};
use crate::record::{Author, SystemEvent};
use crate::store::{Entry, Revision, SystemStore};
use crate::system::System;

/// Why a change is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeError {
    UnknownName(String),
    BlankWhy,
    Edit(EditError),
    VersionOverflow,
    /// The journal record could not be built.
    Record(String),
}

impl SystemStore {
    /// Applies an edit to the named system only; on error the store is unchanged.
    pub fn change(&mut self, name: &str, edit: &Edit, why: &str, author: &Author) -> Result<SystemEvent, ChangeError> {
        let entry = self.entries.get_mut(name);
        let entry = entry.ok_or_else(|| ChangeError::UnknownName(name.into()))?;
        if why.trim().is_empty() {
            return Err(ChangeError::BlankWhy);
        }
        let changed = edit::apply(&entry.system, edit).map_err(ChangeError::Edit)?;
        save(entry, changed, why, author)
    }
}

/// Gives the new content the next package version, saves it as current and returns its journal record.
pub(crate) fn save(
    entry: &mut Entry,
    mut changed: System,
    why: &str,
    author: &Author,
) -> Result<SystemEvent, ChangeError> {
    let next = entry.system.version().0.checked_add(1);
    changed.package.version = Version(next.ok_or(ChangeError::VersionOverflow)?);
    let value = |system| serde_json::to_value::<&System>(system).map_err(|e| ChangeError::Record(e.to_string()));
    let (was, became) = (value(&entry.system)?, value(&changed)?);
    let event = SystemEvent {
        kind: "system_changed".into(),
        who: author.who().clone(),
        package_version: changed.version().0.to_string(),
        data: json!({"system": changed.name, "why": why, "was": was, "became": became}),
    };
    entry.history.push(Revision {
        system: changed.clone(),
        // `Author::new` guarantees a session.
        session: author.who().session.clone().unwrap_or_default(),
    });
    entry.system = changed;
    Ok(event)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Section;
    use crate::store::tests::{author, system};

    fn rule_body(body: &str) -> Edit {
        let mut part = system("web").rules.remove(0);
        part.body = body.into();
        Edit::PutPart {
            section: Section::Rules,
            part,
        }
    }

    #[test]
    fn change_of_one_system_leaves_the_other_and_is_recorded() {
        let mut store = SystemStore::default();
        store.create(system("web"), &author("s7")).unwrap();
        store.create(system("docs"), &author("s7")).unwrap();
        let other = store.get("docs").cloned();
        let edit = rule_body("new");
        let event = store.change("web", &edit, "clearer", &author("s9")).unwrap();
        let mut expected = system("web");
        expected.rules[0].body = "new".into();
        expected.package.version = Version(2);
        assert_eq!(store.get("docs").cloned(), other);
        assert_eq!(store.names(), ["docs", "web"]);
        assert_eq!(event.kind, "system_changed");
        assert_eq!(&event.who, author("s9").who());
        assert_eq!(event.package_version, "2");
        let data = json!({"system": "web", "why": "clearer", "was": system("web"), "became": expected});
        assert_eq!(event.data, data);
        let entry = store.get("web").unwrap();
        assert_eq!(entry.system(), &expected);
        let revision = |system, session: &str| Revision {
            system,
            session: session.into(),
        };
        let history = [revision(system("web"), "s7"), revision(expected, "s9")];
        assert_eq!(entry.history(), history);
    }

    #[test]
    fn refused_changes_leave_the_store_unchanged() {
        let mut store = SystemStore::default();
        store.create(system("web"), &author("s7")).unwrap();
        let mut last = system("last");
        last.package.version = Version(u32::MAX);
        store.create(last, &author("s7")).unwrap();
        let before = store.entries.clone();
        let cases = [
            ("docs", "new", "why", ChangeError::UnknownName("docs".into())),
            ("web", "new", "  ", ChangeError::BlankWhy),
            ("web", "b", "why", ChangeError::Edit(EditError::NoChange)),
            ("last", "new", "why", ChangeError::VersionOverflow),
        ];
        for (name, body, why, error) in cases {
            let result = store.change(name, &rule_body(body), why, &author("s9"));
            assert_eq!(result, Err(error));
            assert_eq!(store.entries, before);
        }
    }
}
