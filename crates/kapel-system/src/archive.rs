//! Archiving a system, refused while a project outside the archive is built by it (R-136).

use serde_json::json;

use crate::record::{LifeAuthor, SystemEvent};
use crate::store::SystemStore;

/// Why archiving a system is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveError {
    UnknownName(String),
    AlreadyArchived(String),
    /// The projects outside the archive that are built by the system.
    InUse(Vec<String>),
    /// The units, as "<project>/<unit>", still at work under the system. Only a caller with the
    /// journal knows them: `SystemStore::archive` never answers this.
    UnitsAtWork(Vec<String>),
}

impl SystemStore {
    /// Archives the named system and returns the journal record; on error the store is unchanged.
    /// `users` are the projects outside the archive that are built by it, as the journal tells.
    pub fn archive(
        &mut self,
        name: &str,
        users: &[String],
        author: impl Into<LifeAuthor>,
    ) -> Result<SystemEvent, ArchiveError> {
        let entry = self.entries.get_mut(name);
        let entry = entry.ok_or_else(|| ArchiveError::UnknownName(name.into()))?;
        if entry.archived {
            return Err(ArchiveError::AlreadyArchived(name.into()));
        }
        if !users.is_empty() {
            return Err(ArchiveError::InUse(users.to_vec()));
        }
        entry.archived = true;
        Ok(SystemEvent {
            kind: "system_archived".into(),
            who: author.into().who().clone(),
            package_version: entry.system.version().0.to_string(),
            data: json!({"system": name}),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::{author, system};
    use kapel_env::change::Actor;

    fn store() -> SystemStore {
        let mut store = SystemStore::default();
        store.create(system("web"), &author("s7")).unwrap();
        store
    }

    #[test]
    fn used_system_is_refused_and_the_answer_names_the_projects() {
        let mut store = store();
        let before = store.entries.clone();
        let users = ["shop".to_string(), "blog".to_string()];
        let refused = store.archive("web", &users, &author("s9"));
        assert_eq!(refused, Err(ArchiveError::InUse(users.to_vec())));
        assert_eq!(store.entries, before);
    }

    #[test]
    fn unused_system_is_archived_with_a_record() {
        let mut store = store();
        let event = store.archive("web", &[], &author("s9")).unwrap();
        assert_eq!(event.kind, "system_archived");
        assert_eq!(&event.who, author("s9").who());
        assert_eq!(event.package_version, "1");
        assert_eq!(event.data, json!({"system": "web"}));
        assert!(store.get("web").unwrap().is_archived());
    }

    #[test]
    fn archived_system_stays_readable_and_copyable() {
        let mut store = store();
        let before = store.get("web").unwrap().clone();
        assert!(!before.is_archived());
        store.archive("web", &[], &author("s9")).unwrap();
        let entry = store.get("web").unwrap();
        assert_eq!(entry.system(), before.system());
        assert_eq!(entry.history(), before.history());
        assert_eq!(store.names(), ["web"]);
        let copied = store.copy_system("web", "docs", &Actor::Center, &author("s9"));
        copied.unwrap();
        assert!(!store.get("docs").unwrap().is_archived());
        assert!(store.get("web").unwrap().is_archived());
    }

    #[test]
    fn unknown_and_repeated_archiving_are_refused() {
        let mut store = store();
        let unknown = store.archive("docs", &[], &author("s9"));
        assert_eq!(unknown, Err(ArchiveError::UnknownName("docs".into())));
        store.archive("web", &[], &author("s9")).unwrap();
        let before = store.entries.clone();
        let repeated = store.archive("web", &[], &author("s9"));
        assert_eq!(repeated, Err(ArchiveError::AlreadyArchived("web".into())));
        assert_eq!(store.entries, before);
    }
}
