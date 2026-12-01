//! Switching a guard or check of one system off or on as a recorded change (R-089, R-088).

use kapel_env::change::{Actor, Change, ChangeError as ClassError};

use crate::change::ChangeError;
use crate::guard::GuardError;
use crate::record::{Author, SystemEvent};
use crate::store::SystemStore;

/// Why a switch is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchError {
    UnknownName(String),
    /// An archived system is readable but not changed (R-136).
    Archived,
    BlankWhy,
    UnknownElement(String),
    /// The element is already in the requested state.
    NoChange,
    /// The class rules refuse the switch.
    Refused(ClassError),
    /// The new version or its journal record could not be saved.
    Save(ChangeError),
}

impl SystemStore {
    /// Changes only `enabled` of one guard or check of the named system's package; on error the store is unchanged.
    pub fn switch_element(
        &mut self,
        name: &str,
        element_id: &str,
        enabled: bool,
        actor: &Actor,
        why: &str,
        author: &Author,
    ) -> Result<SystemEvent, SwitchError> {
        let change = if enabled { Change::SwitchOn } else { Change::SwitchOff };
        let result = self.change_guard(name, element_id, change, actor, why, author);
        result.map_err(translate)
    }
}

fn translate(error: GuardError) -> SwitchError {
    match error {
        GuardError::System(ChangeError::UnknownName(name)) => SwitchError::UnknownName(name),
        GuardError::System(ChangeError::Archived) => SwitchError::Archived,
        GuardError::System(ChangeError::BlankWhy) => SwitchError::BlankWhy,
        GuardError::System(error) => SwitchError::Save(error),
        GuardError::UnknownElement(id) => SwitchError::UnknownElement(id),
        GuardError::NoChange => SwitchError::NoChange,
        GuardError::Refused(error) => SwitchError::Refused(error),
        // Only adding an element gives these; changing one never does.
        other @ (GuardError::Create(_) | GuardError::Disabled | GuardError::Invalid(_)) => {
            SwitchError::Save(ChangeError::Record(format!("{other:?}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::replay;
    use crate::store::tests::{author, system};
    use kapel_env::class::{Class, Element, ElementKind, Topic};

    #[test]
    fn quality_check_switched_off_by_the_center_replays_as_disabled() {
        let mut web = system("web");
        web.package.elements.push(Element {
            id: "style".into(),
            kind: ElementKind::Check,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "keep style".into(),
        });
        let mut store = SystemStore::default();
        let create = store.create(web, &author("s7")).unwrap();
        let off = store.switch_element("web", "style", false, &Actor::Center, "did not help", &author("s9"));
        let events = (1..).zip([create, off.unwrap()]);
        let events: Vec<_> = events.map(|(seq, draft)| draft.into_event(seq, "demo")).collect();
        let replayed = replay(&events).unwrap();
        assert!(!replayed.get("web").unwrap().system().package.elements[1].enabled);
        assert_eq!(replayed, store);
    }

    #[test]
    fn security_check_is_refused_to_the_center_and_the_store_is_unchanged() {
        let mut web = system("web");
        web.package.elements[0].kind = ElementKind::Check;
        let mut store = SystemStore::default();
        store.create(web, &author("s7")).unwrap();
        let before = store.entries.clone();
        let result = store.switch_element("web", "secrets", false, &Actor::Center, "noisy", &author("s9"));
        assert_eq!(result, Err(SwitchError::Refused(ClassError::OwnerWordRequired)));
        assert_eq!(store.entries, before);
    }
}
