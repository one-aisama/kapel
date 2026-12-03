//! Changing one system without changing the others, with a journal record per change (R-012).

use kapel_env::change::Actor;
use kapel_env::package::Version;
use serde_json::json;

use crate::edit::{self, Edit, EditError};
use crate::hookrules;
use crate::record::{Author, SystemEvent};
use crate::replayguard::Breach;
use crate::store::{Entry, Revision, SystemStore};
use crate::system::System;

/// Why a change is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeError {
    UnknownName(String),
    /// An archived system is readable but not changed (R-136).
    Archived,
    BlankWhy,
    Edit(EditError),
    /// A hook changed against the class rules.
    Hook(Breach),
    VersionOverflow,
    /// The journal record could not be built.
    Record(String),
}

impl SystemStore {
    /// Applies an edit to the named system only; on error the store is unchanged.
    pub fn change(
        &mut self,
        name: &str,
        edit: &Edit,
        actor: &Actor,
        why: &str,
        author: &Author,
    ) -> Result<SystemEvent, ChangeError> {
        let entry = self.entries.get_mut(name);
        let entry = entry.ok_or_else(|| ChangeError::UnknownName(name.into()))?;
        if entry.archived {
            return Err(ChangeError::Archived);
        }
        if why.trim().is_empty() {
            return Err(ChangeError::BlankWhy);
        }
        let changed = edit::apply(&entry.system, edit).map_err(ChangeError::Edit)?;
        hookrules::check_hooks(&entry.system.hooks, &changed.hooks, actor).map_err(ChangeError::Hook)?;
        let mut event = save(entry, changed, why, author)?;
        record_owner_word(&mut event, actor);
        Ok(event)
    }
}

/// Puts the owner's word, if that is who asked, into the event data.
pub(crate) fn record_owner_word(event: &mut SystemEvent, actor: &Actor) {
    if let (Actor::OwnerWord(word), Some(data)) = (actor, event.data.as_object_mut()) {
        data.insert("owner_word".into(), json!(word.reference()));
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
        restored: false,
    });
    entry.system = changed;
    Ok(event)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::content::{ActionKind, Hook, Moment, Part};
    use crate::edit::Section;
    use crate::replayguard::Rule;
    use crate::store::tests::{author, system};
    use kapel_env::change::ChangeError as ClassError;
    use kapel_env::class::{Class, Topic};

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
        let event = store
            .change("web", &edit, &Actor::Center, "clearer", &author("s9"))
            .unwrap();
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
            restored: false,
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
            let result = store.change(name, &rule_body(body), &Actor::Center, why, &author("s9"));
            assert_eq!(result, Err(error));
            assert_eq!(store.entries, before);
        }
    }

    #[test]
    fn archived_system_is_not_changed() {
        let mut store = SystemStore::default();
        store.create(system("web"), &author("s7")).unwrap();
        store.archive("web", &[], &author("s7")).unwrap();
        let before = store.entries.clone();
        let result = store.change("web", &rule_body("new"), &Actor::Center, "why", &author("s9"));
        assert_eq!(result, Err(ChangeError::Archived));
        assert_eq!(store.entries, before);
    }

    pub(crate) fn hook(class: Class) -> Hook {
        Hook {
            part: Part {
                id: "scan".into(),
                description: "Scans changed files".into(),
                location: "hooks/scan".into(),
                body: "scan".into(),
                roles: Vec::new(),
            },
            moment: Moment::AfterAction,
            action: ActionKind::ChangeFile,
            enabled: true,
            class,
            topic: Topic::Other,
        }
    }

    fn put_hook(class: Class, alter: impl FnOnce(&mut Hook)) -> Edit {
        let mut changed = hook(class);
        alter(&mut changed);
        Edit::PutHook(changed)
    }

    fn hooked(hooks: Vec<Hook>) -> SystemStore {
        let mut web = system("web");
        web.hooks = hooks;
        let mut store = SystemStore::default();
        store.create(web, &author("s7")).unwrap();
        store
    }

    fn refused(rule: Rule) -> Result<SystemEvent, ChangeError> {
        let element = "scan".into();
        Err(ChangeError::Hook(Breach { element, rule }))
    }

    #[test]
    fn security_hook_changes_need_the_owners_word() {
        let edits = [
            put_hook(Class::Security, |h| h.enabled = false),
            put_hook(Class::Security, |h| h.part.body = "looser".into()),
            put_hook(Class::Security, |h| h.class = Class::Quality),
            Edit::RemoveHook { id: "scan".into() },
        ];
        let owner = Actor::owner_word("J-7").unwrap();
        for edit in edits {
            let mut store = hooked(vec![hook(Class::Security)]);
            let before = store.entries.clone();
            let center = store.change("web", &edit, &Actor::Center, "why", &author("s9"));
            assert_eq!(center, refused(Rule::Refused(ClassError::OwnerWordRequired)));
            assert_eq!(store.entries, before);
            let event = store.change("web", &edit, &owner, "why", &author("s9")).unwrap();
            assert_eq!(event.data["owner_word"], "J-7");
        }
    }

    #[test]
    fn center_adds_hooks_and_edits_quality_ones_without_the_word() {
        let mut store = hooked(vec![]);
        let edits = [
            put_hook(Class::Quality, |_| {}),
            put_hook(Class::Quality, |h| h.part.body = "other".into()),
            Edit::RemoveHook { id: "scan".into() },
        ];
        for edit in edits {
            let event = store.change("web", &edit, &Actor::Center, "why", &author("s9"));
            assert_eq!(event.unwrap().data.get("owner_word"), None);
        }
        let before = store.entries.clone();
        let disabled = put_hook(Class::Quality, |h| h.enabled = false);
        let result = store.change("web", &disabled, &Actor::Center, "why", &author("s9"));
        assert_eq!(result, refused(Rule::AddedDisabled));
        assert_eq!(store.entries, before);
    }
}
