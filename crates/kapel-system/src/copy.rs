//! Copying a system into a new one that names its origin (R-136, R-088).

use kapel_env::change::Actor;
use serde_json::json;

use crate::record::{LifeAuthor, SystemEvent};
use crate::store::{Origin, StoreError, SystemStore};
use crate::system::check_counter;

/// Why a copy of a system is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyError {
    UnknownSource(String),
    /// The checks of a new system refuse the copy.
    Refused(StoreError),
}

impl SystemStore {
    /// Saves the current content of `source` under `new_name` and returns the journal record;
    /// on error the store is unchanged. The checks are those of `create_with` (R-088).
    pub fn copy_system(
        &mut self,
        source: &str,
        new_name: &str,
        actor: &Actor,
        author: impl Into<LifeAuthor>,
    ) -> Result<SystemEvent, CopyError> {
        if let Some(entry) = self.entries.get(source) {
            let mut counters = entry.system.counters.iter();
            let checked = counters.try_for_each(check_counter);
            checked.map_err(|e| CopyError::Refused(StoreError::Invalid(e)))?;
        }
        self.copy_stored(source, new_name, actor, author)
    }

    /// `copy_system` without the counter check, for replay: an old journal still opens.
    pub(crate) fn copy_stored(
        &mut self,
        source: &str,
        new_name: &str,
        actor: &Actor,
        author: impl Into<LifeAuthor>,
    ) -> Result<SystemEvent, CopyError> {
        let entry = self.entries.get(source);
        let entry = entry.ok_or_else(|| CopyError::UnknownSource(source.into()))?;
        let origin = Origin {
            system: source.into(),
            version: entry.system.version().0,
        };
        let mut copy = entry.system.clone();
        copy.name = new_name.into();
        let created = self.save_new(copy, actor, author.into().who());
        let mut event = created.map_err(CopyError::Refused)?;
        event.kind = "system_copied".into();
        event.data["origin"] = json!({"system": origin.system, "version": origin.version});
        if let Some(saved) = self.entries.get_mut(new_name) {
            saved.origin = Some(origin);
        }
        Ok(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Revision;
    use crate::store::tests::{author, system};
    use crate::system::{System, SystemError};
    use kapel_env::change::Change;
    use kapel_journal::Who;
    use kapel_model::Role;

    fn store() -> SystemStore {
        let mut store = SystemStore::default();
        store.create(system("web"), &author("s7")).unwrap();
        store
    }

    fn copy(store: &mut SystemStore, new_name: &str, actor: &Actor) -> Result<SystemEvent, CopyError> {
        store.copy_system("web", new_name, actor, &author("s9"))
    }

    fn switch_off(store: &mut SystemStore, name: &str) {
        let owner = Actor::owner_word("J-7").unwrap();
        let off = Change::SwitchOff;
        let changed = store.change_guard(name, "secrets", off, &owner, "noisy", &author("s7"));
        changed.unwrap();
    }

    #[test]
    fn copy_has_the_same_parts_and_names_its_origin() {
        let mut store = store();
        let source = store.get("web").cloned();
        let event = copy(&mut store, "docs", &Actor::Center).unwrap();
        let expected = system("docs");
        assert_eq!(event.kind, "system_copied");
        assert_eq!(&event.who, author("s9").who());
        assert_eq!(event.package_version, "1");
        assert_eq!(event.data["system"], "docs");
        assert_eq!(event.data["origin"], json!({"system": "web", "version": 1}));
        let content: System = serde_json::from_value(event.data["content"].clone()).unwrap();
        assert_eq!(content, expected);
        let entry = store.get("docs").unwrap();
        assert_eq!(entry.system(), &expected);
        let origin = Origin {
            system: "web".into(),
            version: 1,
        };
        assert_eq!(entry.origin(), Some(&origin));
        let revision = Revision {
            system: expected,
            session: "s9".into(),
            restored: false,
        };
        assert_eq!(entry.history(), [revision]);
        assert_eq!(store.get("web"), source.as_ref());
        assert_eq!(store.get("web").unwrap().origin(), None);
    }

    #[test]
    fn later_change_of_the_copy_leaves_the_source() {
        let mut store = store();
        copy(&mut store, "docs", &Actor::Center).unwrap();
        let source = store.get("web").cloned();
        switch_off(&mut store, "docs");
        assert!(!store.get("docs").unwrap().system().package.elements[0].enabled);
        assert_eq!(store.get("web"), source.as_ref());
    }

    #[test]
    fn refused_copies_leave_the_store_unchanged() {
        let mut store = store();
        let before = store.entries.clone();
        let unknown = store.copy_system("none", "docs", &Actor::Center, &author("s9"));
        assert_eq!(unknown, Err(CopyError::UnknownSource("none".into())));
        let cases = [
            (" ", StoreError::Invalid(SystemError::BlankName)),
            ("docs ", StoreError::InvalidName("docs ".into())),
            ("web", StoreError::Duplicate("web".into())),
        ];
        for (name, error) in cases {
            let refused = Err(CopyError::Refused(error));
            assert_eq!(copy(&mut store, name, &Actor::Center), refused);
        }
        assert_eq!(store.entries, before);
    }

    #[test]
    fn an_owner_copy_of_switched_off_security_still_needs_the_word() {
        let mut store = store();
        switch_off(&mut store, "web");
        let before = store.entries.clone();
        let owner = LifeAuthor::new(Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        });
        let refused = store.copy_system("web", "docs", &Actor::Center, owner.unwrap());
        let required = StoreError::OwnerWordRequired("secrets".into());
        assert_eq!(refused, Err(CopyError::Refused(required)));
        assert_eq!(store.entries, before);
    }

    #[test]
    fn switched_off_security_is_copied_only_by_the_owner_word() {
        let mut store = store();
        switch_off(&mut store, "web");
        let before = store.entries.clone();
        let required = StoreError::OwnerWordRequired("secrets".into());
        let refused = Err(CopyError::Refused(required));
        assert_eq!(copy(&mut store, "docs", &Actor::Center), refused);
        assert_eq!(store.entries, before);
        let owner = Actor::owner_word("J-8").unwrap();
        let event = copy(&mut store, "docs", &owner).unwrap();
        assert_eq!(event.data["owner_word"], "J-8");
        assert_eq!(event.data["origin"], json!({"system": "web", "version": 2}));
    }
}
