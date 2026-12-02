//! Changing and adding the guards and checks of one system under the class rules (R-012, R-088).

use kapel_env::change::{self, Actor, Change, apply_change};
use kapel_env::class::{CreateError, Element, create_element};

use crate::change::{ChangeError, record_owner_word, save};
use crate::record::{Author, SystemEvent};
use crate::store::{Entry, SystemStore};
use crate::system::SystemError;

/// Why a change or addition of a guard or check is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardError {
    /// Unknown or archived system, blank reason or a failure while saving.
    System(ChangeError),
    UnknownElement(String),
    /// The class rules refuse the change.
    Refused(change::ChangeError),
    NoChange,
    Create(CreateError),
    /// A new element must be switched on.
    Disabled,
    Invalid(SystemError),
}

impl SystemStore {
    /// Changes one element of the named system's package; on error the store is unchanged.
    pub fn change_guard(
        &mut self,
        name: &str,
        element_id: &str,
        change: Change,
        actor: &Actor,
        why: &str,
        author: &Author,
    ) -> Result<SystemEvent, GuardError> {
        let entry = editable(self, name, why)?;
        let mut changed = entry.system.clone();
        let element = changed.package.elements.iter_mut().find(|e| e.id == element_id);
        let element = element.ok_or_else(|| GuardError::UnknownElement(element_id.into()))?;
        let next = apply_change(element, change, actor).map_err(GuardError::Refused)?;
        if next == *element {
            return Err(GuardError::NoChange);
        }
        *element = next;
        let mut event = save(entry, changed, why, author).map_err(GuardError::System)?;
        record_owner_word(&mut event, actor);
        Ok(event)
    }

    /// Appends a new, switched-on element to the named system's package; on error the store is unchanged.
    pub fn add_guard(
        &mut self,
        name: &str,
        element: Element,
        why: &str,
        author: &Author,
    ) -> Result<SystemEvent, GuardError> {
        let entry = editable(self, name, why)?;
        let Element {
            id,
            kind,
            topic,
            class,
            text,
            enabled,
        } = element;
        let checked = create_element(&id, kind, topic, Some(class), &text).map_err(GuardError::Create)?;
        if !enabled {
            return Err(GuardError::Disabled);
        }
        let mut changed = entry.system.clone();
        changed.package.elements.push(checked);
        changed.validate().map_err(GuardError::Invalid)?;
        save(entry, changed, why, author).map_err(GuardError::System)
    }
}

/// The named system, provided it is not archived and the reason for changing it is given.
fn editable<'a>(store: &'a mut SystemStore, name: &str, why: &str) -> Result<&'a mut Entry, GuardError> {
    let entry = store.entries.get_mut(name);
    let entry = entry.ok_or_else(|| GuardError::System(ChangeError::UnknownName(name.into())))?;
    if entry.archived {
        return Err(GuardError::System(ChangeError::Archived));
    }
    if why.trim().is_empty() {
        return Err(GuardError::System(ChangeError::BlankWhy));
    }
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::{author, system};
    use kapel_env::class::{Class, ElementKind, Topic};

    fn store() -> SystemStore {
        let mut store = SystemStore::default();
        store.create(system("a"), &author("s7")).unwrap();
        store.create(system("b"), &author("s7")).unwrap();
        store
    }

    fn element(topic: Topic, class: Class) -> Element {
        Element {
            id: "style".into(),
            kind: ElementKind::Check,
            class,
            topic,
            enabled: true,
            text: "keep style".into(),
        }
    }

    fn switch_off(store: &mut SystemStore, id: &str, actor: &Actor) -> Result<SystemEvent, GuardError> {
        store.change_guard("a", id, Change::SwitchOff, actor, "noisy", &author("s9"))
    }

    #[test]
    fn center_cannot_switch_off_security() {
        let mut store = store();
        let before = store.entries.clone();
        let refused = GuardError::Refused(change::ChangeError::OwnerWordRequired);
        assert_eq!(switch_off(&mut store, "secrets", &Actor::Center), Err(refused));
        assert_eq!(store.entries, before);
    }

    #[test]
    fn owner_word_switches_off_security_and_is_recorded() {
        let mut store = store();
        let owner = Actor::owner_word("J-7").unwrap();
        let event = switch_off(&mut store, "secrets", &owner).unwrap();
        assert_eq!(event.kind, "system_changed");
        assert_eq!(event.package_version, "2");
        assert_eq!(event.data["owner_word"], "J-7");
        assert!(!store.get("a").unwrap().system().package.elements[0].enabled);
    }

    #[test]
    fn quality_change_in_one_system_leaves_the_other() {
        let mut store = store();
        for name in ["a", "b"] {
            let quality = element(Topic::Other, Class::Quality);
            store.add_guard(name, quality, "style", &author("s9")).unwrap();
        }
        let other = store.get("b").cloned();
        let event = switch_off(&mut store, "style", &Actor::Center).unwrap();
        assert_eq!(event.data.get("owner_word"), None);
        assert!(!store.get("a").unwrap().system().package.elements[1].enabled);
        assert_eq!(store.get("b").cloned(), other);
    }

    #[test]
    fn forced_security_topic_is_not_added_as_quality() {
        let mut store = store();
        let before = store.entries.clone();
        let forced = element(Topic::Secrets, Class::Quality);
        let refused = GuardError::Create(CreateError::SecurityTopicNotQuality);
        assert_eq!(store.add_guard("a", forced, "style", &author("s9")), Err(refused));
        assert_eq!(store.entries, before);
    }

    fn archived() -> SystemStore {
        let mut store = store();
        store.archive("a", &[], &author("s7")).unwrap();
        store
    }

    #[test]
    fn guard_of_an_archived_system_is_not_changed() {
        let mut store = archived();
        let before = store.entries.clone();
        let owner = Actor::owner_word("J-7").unwrap();
        let refused = GuardError::System(ChangeError::Archived);
        assert_eq!(switch_off(&mut store, "secrets", &owner), Err(refused));
        assert_eq!(store.entries, before);
    }

    #[test]
    fn guard_is_not_added_to_an_archived_system() {
        let mut store = archived();
        let before = store.entries.clone();
        let quality = element(Topic::Other, Class::Quality);
        let refused = GuardError::System(ChangeError::Archived);
        assert_eq!(store.add_guard("a", quality, "style", &author("s9")), Err(refused));
        assert_eq!(store.entries, before);
    }
}
