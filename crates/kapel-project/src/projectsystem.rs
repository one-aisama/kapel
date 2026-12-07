//! The system a project is built by, switched by the owner and folded from the journal (R-135, R-136).

use crate::registry::registry;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_system::store::SystemStore;
use serde_json::{Value, json};
use std::fmt;

/// The kind of the event of a switch, with data `{system, from}`.
pub const SWITCHED: &str = "project_system_switched";

/// Why a switch of the system is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchError {
    NotRegistered,
    NotOwner,
    UnknownSystem,
    ArchivedSystem,
    Unchanged,
}

impl fmt::Display for SwitchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotRegistered => "the project is not registered",
            Self::NotOwner => "only the owner may switch the system",
            Self::UnknownSystem => "there is no system with this name",
            Self::ArchivedSystem => "the system is archived",
            Self::Unchanged => "the project is already built by this system",
        })
    }
}

/// The system of the project's last counted switch: the owner's, after the counted registration, with a name.
pub fn current_system(project: &str, events: &[Recorded]) -> Option<String> {
    let counted = registry(events).into_iter().find(|reg| reg.card.name == project)?;
    events
        .iter()
        .skip_while(|event| registry(std::slice::from_ref(*event)).first() != Some(&counted))
        .map(Recorded::event)
        .filter(|event| event.kind == SWITCHED && event.project == project && event.who.role == Role::Owner)
        .filter_map(|event| event.data.as_ref()?.get("system").and_then(Value::as_str))
        .filter(|name| !name.trim().is_empty())
        .last()
        .map(str::to_string)
}

/// The event of the owner's switch with `seq` 0, for the caller to append.
pub fn switch_system(
    project: &str,
    events: &[Recorded],
    who: Who,
    system: &str,
    store: &SystemStore,
) -> Result<Event, SwitchError> {
    if !registry(events).iter().any(|reg| reg.card.name == project) {
        return Err(SwitchError::NotRegistered);
    }
    if who.role != Role::Owner {
        return Err(SwitchError::NotOwner);
    }
    let entry = store.get(system).ok_or(SwitchError::UnknownSystem)?;
    if entry.is_archived() {
        return Err(SwitchError::ArchivedSystem);
    }
    let from = current_system(project, events);
    if from.as_deref() == Some(system) {
        return Err(SwitchError::Unchanged);
    }
    Ok(Event {
        seq: 0,
        kind: SWITCHED.to_string(),
        project: project.to_string(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(json!({"system": system, "from": from})),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{archive_project, archived};
    use crate::card::{ProjectKind, register};
    use crate::registry::registration_event;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Journal, read_all};
    use kapel_system::record::Author;
    use kapel_system::system::System;

    #[test]
    fn the_current_system_of_a_project_is_folded_from_a_journal() -> Result<(), Box<dyn std::error::Error>> {
        let package = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
        let p = register(1, "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        let q = register(2, "q", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        let p = registration_event(&p, who(Role::Owner))?;
        let q = registration_event(&q, who(Role::Owner))?;
        let switch = |project: &str, role, system: Value| Event {
            kind: "project_system_switched".into(),
            project: project.into(),
            who: who(role),
            data: Some(json!({"system": system, "from": null})),
            ..p.clone()
        };
        let dir = std::env::temp_dir().join(format!("kapel-project-system-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        let mut after = |written: Vec<Event>| -> Result<_, Box<dyn std::error::Error>> {
            for event in written {
                journal.append(event)?;
            }
            let events = read_all(&path)?.events;
            Ok((current_system("p", &events), current_system("q", &events)))
        };

        let early = switch("p", Role::Owner, json!("early"));
        assert_eq!(after(vec![early, p.clone(), q])?, (None, None));
        let first = switch("p", Role::Owner, json!("web"));
        assert_eq!(after(vec![first])?, (Some("web".into()), None));
        let ignored = vec![
            switch("p", Role::Center, json!("forged")),
            switch("p", Role::Owner, json!(" ")),
            switch("p", Role::Owner, json!(1)),
        ];
        assert_eq!(after(ignored)?, (Some("web".into()), None));
        let second = switch("p", Role::Owner, json!("docs"));
        assert_eq!(after(vec![second])?, (Some("docs".into()), None));
        let own = switch("q", Role::Owner, json!("web"));
        assert_eq!(after(vec![own])?, (Some("docs".into()), Some("web".into())));

        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let mut store = SystemStore::default();
        for name in ["web", "docs", "old"] {
            let system = System {
                name: name.into(),
                logic: "build in steps".into(),
                steps: vec![],
                rules: vec![],
                utilities: vec![],
                hooks: vec![],
                watchers: vec![],
                counters: vec![],
                plan_template: "template".into(),
                package: Package {
                    version: Version(1),
                    elements: vec![],
                    docs: vec![],
                },
            };
            store.create(system, &author).map_err(|e| format!("{e:?}"))?;
        }
        store.archive("old", &[], &author).map_err(|e| format!("{e:?}"))?;
        let events = read_all(&path)?.events;
        let words = [
            SwitchError::NotRegistered,
            SwitchError::NotOwner,
            SwitchError::UnknownSystem,
            SwitchError::ArchivedSystem,
            SwitchError::Unchanged,
        ];
        assert_eq!(
            words.map(|e| e.to_string()),
            [
                "the project is not registered",
                "only the owner may switch the system",
                "there is no system with this name",
                "the system is archived",
                "the project is already built by this system",
            ]
        );
        let refusals = [
            ("r", Role::Owner, "web", SwitchError::NotRegistered),
            ("p", Role::Center, "web", SwitchError::NotOwner),
            ("p", Role::Owner, "none", SwitchError::UnknownSystem),
            ("p", Role::Owner, "old", SwitchError::ArchivedSystem),
            ("p", Role::Owner, "docs", SwitchError::Unchanged),
        ];
        for (project, role, name, error) in refusals {
            let refused = switch_system(project, &events, who(role), name, &store);
            assert_eq!(refused, Err(error));
        }
        // An archived project may switch its system; two switches in a row carry the right `from`.
        let archive = archive_project("p", &events, who(Role::Owner)).map_err(|e| format!("{e:?}"))?;
        after(vec![archive])?;
        for (name, from) in [("web", "docs"), ("docs", "web")] {
            let events = read_all(&path)?.events;
            assert!(archived("p", &events));
            let event = switch_system("p", &events, who(Role::Owner), name, &store).map_err(|e| format!("{e:?}"))?;
            assert_eq!(event.seq, 0);
            assert_eq!(event.data, Some(json!({"system": name, "from": from})));
            assert_eq!(after(vec![event])?, (Some(name.into()), Some("web".into())));
        }
        // The first switch of a project comes from no system.
        let r = register(3, "r", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        after(vec![registration_event(&r, who(Role::Owner))?])?;
        let events = read_all(&path)?.events;
        let first = switch_system("r", &events, who(Role::Owner), "web", &store).map_err(|e| format!("{e:?}"))?;
        assert_eq!(first.data, Some(json!({"system": "web", "from": null})));
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
