//! Returning the previous version of a system's package when the current one is reported broken (R-096).

use kapel_env::change::Actor;

use crate::change::{ChangeError, save};
use crate::hookrules::check_hooks;
use crate::record::{Author, SystemEvent};
use crate::replayguard::{Breach, recheck};
use crate::store::SystemStore;

/// Why nothing was restored; the store is unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreRefused {
    UnknownName(String),
    Archived,
    /// The reported version is not the current one, so an earlier report already acted.
    NotCurrent,
    /// No revision before the current one, or the way back leads into an earlier restore.
    NoPrevious,
    /// The previous content would weaken, switch off or drop a security element (R-088).
    Refused(Breach),
    Save(ChangeError),
}

impl SystemStore {
    /// Saves the content before the current version as a new, higher version, if `broken_version` is current.
    pub fn restore_previous(
        &mut self,
        name: &str,
        broken_version: u32,
        why: &str,
        author: &Author,
    ) -> Result<SystemEvent, RestoreRefused> {
        let entry = self.entries.get_mut(name);
        let entry = entry.ok_or_else(|| RestoreRefused::UnknownName(name.into()))?;
        if entry.archived {
            return Err(RestoreRefused::Archived);
        }
        if why.trim().is_empty() {
            return Err(RestoreRefused::Save(ChangeError::BlankWhy));
        }
        if entry.system.version().0 != broken_version {
            return Err(RestoreRefused::NotCurrent);
        }
        let current = entry.history.len() - 1;
        let Some(previous) = current.checked_sub(1) else {
            return Err(RestoreRefused::NoPrevious);
        };
        if entry.history[current].restored || entry.history[previous].restored {
            return Err(RestoreRefused::NoPrevious);
        }
        let restored = entry.history[previous].system.clone();
        let breach = recheck(&entry.system.package, &restored.package, &Actor::Center)
            .and_then(|()| check_hooks(&entry.system.hooks, &restored.hooks, &Actor::Center));
        breach.map_err(RestoreRefused::Refused)?;
        let mut event = save(entry, restored, why, author).map_err(RestoreRefused::Save)?;
        if let (Some(data), Some(revision)) = (event.data.as_object_mut(), entry.history.last_mut()) {
            data.insert("restored".into(), true.into());
            revision.restored = true;
        }
        Ok(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{ActionKind, Hook, Moment, Part};
    use crate::edit::{Edit, Section};
    use crate::replay::replay;
    use crate::replayguard::Rule;
    use crate::store::Revision;
    use crate::store::tests::{author, system};
    use kapel_env::change::ChangeError as ClassError;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::Version;

    fn broken(store: &mut SystemStore) -> Vec<SystemEvent> {
        let mut part = system("web").rules.remove(0);
        part.body = "broken".into();
        let edit = Edit::PutPart {
            section: Section::Rules,
            part,
        };
        let created = store.create(system("web"), &author("s7")).unwrap();
        let changed = store.change("web", &edit, &Actor::Center, "worse", &author("s8"));
        vec![created, changed.unwrap()]
    }

    #[test]
    fn restore_returns_the_previous_content_and_replays() {
        let mut store = SystemStore::default();
        let mut events = broken(&mut store);
        events.push(store.restore_previous("web", 2, "guard broke", &author("s9")).unwrap());
        let mut expected = system("web");
        expected.package.version = Version(3);
        assert_eq!(store.get("web").unwrap().system(), &expected);
        assert_eq!(events[2].kind, "system_changed");
        assert_eq!(events[2].package_version, "3");
        let journal = (1..).zip(events).map(|(seq, event)| event.into_event(seq, "demo"));
        assert_eq!(replay(&journal.collect::<Vec<_>>()).unwrap(), store);
    }

    #[test]
    fn second_report_for_the_same_version_changes_nothing() {
        let mut store = SystemStore::default();
        broken(&mut store);
        store.restore_previous("web", 2, "guard broke", &author("s9")).unwrap();
        let before = store.entries.clone();
        for (version, refused) in [(2, RestoreRefused::NotCurrent), (3, RestoreRefused::NoPrevious)] {
            let result = store.restore_previous("web", version, "again", &author("s9"));
            assert_eq!(result, Err(refused));
            assert_eq!(store.entries, before);
        }
        let first = store.restore_previous("docs", 1, "why", &author("s9"));
        assert_eq!(first, Err(RestoreRefused::UnknownName("docs".into())));
    }

    #[test]
    fn restore_that_drops_a_security_guard_is_refused() {
        let mut bare = system("web");
        bare.package.elements.clear();
        let mut store = SystemStore::default();
        store.create(bare, &author("s7")).unwrap();
        let mut guarded = system("web");
        guarded.package.version = Version(2);
        let entry = store.entries.get_mut("web").unwrap();
        entry.history.push(Revision {
            system: guarded.clone(),
            session: "s8".into(),
            restored: false,
        });
        entry.system = guarded;
        let before = store.entries.clone();
        let result = store.restore_previous("web", 2, "why", &author("s9"));
        let refused = Breach {
            element: "secrets".into(),
            rule: Rule::Refused(ClassError::OwnerWordRequired),
        };
        assert_eq!(result, Err(RestoreRefused::Refused(refused)));
        assert_eq!(store.entries, before);
    }

    #[test]
    fn restore_after_a_switch_off_and_on_returns_the_switched_on_version() {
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
        let mut events = vec![store.create(web, &author("s7")).unwrap()];
        for on in [false, true] {
            let switched = store.switch_element("web", "style", on, &Actor::Center, "why", &author("s8"));
            events.push(switched.unwrap());
        }
        let good = store.get("web").unwrap().system().clone();
        let mut part = good.rules[0].clone();
        part.body = "broken".into();
        let edit = Edit::PutPart {
            section: Section::Rules,
            part,
        };
        events.push(
            store
                .change("web", &edit, &Actor::Center, "worse", &author("s8"))
                .unwrap(),
        );
        events.push(store.restore_previous("web", 4, "broke", &author("s9")).unwrap());
        let mut expected = good;
        expected.package.version = Version(5);
        assert_eq!(store.get("web").unwrap().system(), &expected);
        let journal = (1..).zip(events).map(|(seq, event)| event.into_event(seq, "demo"));
        assert_eq!(replay(&journal.collect::<Vec<_>>()).unwrap(), store);
    }

    #[test]
    fn restore_that_drops_a_security_hook_is_refused() {
        let mut store = SystemStore::default();
        store.create(system("web"), &author("s7")).unwrap();
        let mut hooked = system("web");
        hooked.package.version = Version(2);
        hooked.hooks.push(Hook {
            part: Part {
                id: "scan".into(),
                description: "Scans changed files".into(),
                location: "hooks/scan".into(),
                body: "scan".into(),
            },
            moment: Moment::AfterAction,
            action: ActionKind::ChangeFile,
            enabled: true,
            class: Class::Security,
            topic: Topic::Other,
        });
        let entry = store.entries.get_mut("web").unwrap();
        entry.history.push(Revision {
            system: hooked.clone(),
            session: "s8".into(),
            restored: false,
        });
        entry.system = hooked;
        let before = store.entries.clone();
        let result = store.restore_previous("web", 2, "why", &author("s9"));
        let refused = Breach {
            element: "scan".into(),
            rule: Rule::Refused(ClassError::OwnerWordRequired),
        };
        assert_eq!(result, Err(RestoreRefused::Refused(refused)));
        assert_eq!(store.entries, before);
    }
}
