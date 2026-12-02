//! The system a unit works under, and the projects that use a system (R-135, R-136).

use crate::archive::archived;
use crate::projectsystem::current_system;
use crate::registry::registry;
use kapel_journal::{Event, Recorded, State, Who};
use kapel_model::{Role, UnitStatus};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The kind of the record of a give-out, with data `{system}`.
const GIVEN_OUT: &str = "unit_given_out";

/// The event of a give-out with `seq` 0, for the caller to append at each give-out of the unit.
/// `None` when the project has no system.
pub fn given_out_event(project: &str, unit: &str, events: &[Recorded]) -> Option<Event> {
    let system = current_system(project, events)?;
    Some(Event {
        seq: 0,
        kind: GIVEN_OUT.to_string(),
        project: project.to_string(),
        who: Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        },
        unit: Some(unit.to_string()),
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(json!({"system": system})),
    })
}

/// The system the project had at the unit's latest give-out, as the program recorded it.
/// `None` when no give-out of the unit was recorded.
pub fn system_of_unit(project: &str, unit: &str, events: &[Recorded]) -> Option<String> {
    events
        .iter()
        .map(Recorded::event)
        .filter(|event| event.kind == GIVEN_OUT && event.who.role == Role::Program)
        .filter(|event| event.project == project && event.unit.as_deref() == Some(unit))
        .filter_map(|event| event.data.as_ref()?.get("system").and_then(Value::as_str))
        .rfind(|name| !name.trim().is_empty())
        .map(str::to_string)
}

/// The registered projects, not archived, whose current system is this one, in registry order.
/// This is the list `SystemStore::archive` takes.
pub fn users_of(system: &str, events: &[Recorded]) -> Vec<String> {
    registry(events)
        .into_iter()
        .map(|reg| reg.card.name)
        .filter(|name| !archived(name, events) && current_system(name, events).as_deref() == Some(system))
        .collect()
}

/// The units still at work that were last given out under this system, as "<project>/<unit>", sorted.
/// A unit in the list, done, dropped or without a status is not at work; archived projects do not count.
pub fn units_at_work(system: &str, events: &[Recorded]) -> Vec<String> {
    use UnitStatus::{Done, Dropped, InList};
    let state = State::from_events(events);
    let given: BTreeSet<(&str, &str)> = events
        .iter()
        .map(Recorded::event)
        .filter(|event| event.kind == GIVEN_OUT)
        .filter_map(|event| Some((event.project.as_str(), event.unit.as_deref()?)))
        .collect();
    let names: BTreeSet<String> = given
        .into_iter()
        .filter(|(project, unit)| {
            state
                .status_in(project, unit)
                .is_some_and(|status| !matches!(status, InList | Done | Dropped))
        })
        .filter(|(project, unit)| system_of_unit(project, unit, events).as_deref() == Some(system))
        .filter(|(project, _)| !archived(project, events))
        .map(|(project, unit)| format!("{project}/{unit}"))
        .collect();
    names.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{ArchiveError as ReturnError, archive_project, return_project};
    use crate::card::{ProjectKind, register};
    use crate::projectsystem::switch_system;
    use crate::registry::registration_event;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::state::STATUS_KIND;
    use kapel_journal::{Journal, read_all};
    use kapel_system::archive::ArchiveError;
    use kapel_system::record::Author;
    use kapel_system::store::SystemStore;
    use kapel_system::system::System;

    fn who(role: Role) -> Who {
        Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        }
    }

    /// A package, the author of the center and a store with the systems "web" and "docs".
    fn two_systems() -> Result<(Package, Author, SystemStore), Box<dyn std::error::Error>> {
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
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
        let mut store = SystemStore::default();
        for name in ["web", "docs"] {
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
                package: package.clone(),
            };
            store.create(system, &author).map_err(|e| format!("{e:?}"))?;
        }
        Ok((package, author, store))
    }

    #[test]
    fn units_at_work_are_named_by_the_system_of_their_latest_give_out() -> Result<(), Box<dyn std::error::Error>> {
        let (package, _, store) = two_systems()?;
        let dir = std::env::temp_dir().join(format!("kapel-project-unitsatwork-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        let mut append = |event: Event| -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
            journal.append(event)?;
            Ok(read_all(&path)?.events)
        };
        let mut events = Vec::new();
        for (number, name) in (1..).zip(["p", "gone"]) {
            let reg = register(number, name, ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
            events = append(registration_event(&reg, who(Role::Owner))?)?;
            let switched = switch_system(name, &events, who(Role::Owner), "web", &store);
            events = append(switched.map_err(|e| format!("{e:?}"))?)?;
        }
        let status = |record: &Event, status: &str| Event {
            kind: STATUS_KIND.into(),
            data: Some(json!({"status": status})),
            ..record.clone()
        };
        for (project, unit, last) in [
            ("p", "U-run", "running"),
            ("p", "U-queue", "in_merge_queue"),
            ("p", "U-merged", "merged"),
            ("p", "U-done", "done"),
            ("p", "U-dropped", "dropped"),
            ("p", "U-back", "in_list"),
            ("p", "U-again", "running"),
            ("gone", "U-gone", "running"),
        ] {
            let record = given_out_event(project, unit, &events).ok_or("no record")?;
            append(record.clone())?;
            // Given out twice: named once.
            append(record.clone())?;
            append(status(&record, "running"))?;
            events = append(status(&record, last))?;
        }
        let at_work = ["gone/U-gone", "p/U-again", "p/U-merged", "p/U-queue", "p/U-run"];
        assert_eq!(units_at_work("web", &events), at_work);

        let switched = switch_system("p", &events, who(Role::Owner), "docs", &store);
        events = append(switched.map_err(|e| format!("{e:?}"))?)?;
        assert_eq!(units_at_work("web", &events), at_work);
        assert!(units_at_work("docs", &events).is_empty());
        events = append(given_out_event("p", "U-again", &events).ok_or("no record")?)?;
        assert_eq!(units_at_work("docs", &events), ["p/U-again"]);
        events = append(archive_project("gone", &events, who(Role::Owner)).map_err(|e| format!("{e:?}"))?)?;
        assert_eq!(units_at_work("web", &events), ["p/U-merged", "p/U-queue", "p/U-run"]);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn units_at_work_do_not_mix_projects_sharing_a_unit_id() -> Result<(), Box<dyn std::error::Error>> {
        let (package, _, store) = two_systems()?;
        let dir = std::env::temp_dir().join(format!("kapel-project-sharedunit-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        let mut append = |event: Event| -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
            journal.append(event)?;
            Ok(read_all(&path)?.events)
        };
        let mut events = Vec::new();
        for (number, name) in (1..).zip(["a", "b"]) {
            let reg = register(number, name, ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
            events = append(registration_event(&reg, who(Role::Owner))?)?;
            let switched = switch_system(name, &events, who(Role::Owner), "web", &store);
            events = append(switched.map_err(|e| format!("{e:?}"))?)?;
        }
        // Project "a" runs U-1; project "b" has U-1 done.
        for (project, last) in [("a", "running"), ("b", "done")] {
            let record = given_out_event(project, "U-1", &events).ok_or("no record")?;
            append(record.clone())?;
            events = append(Event {
                kind: STATUS_KIND.into(),
                data: Some(json!({"status": last})),
                ..record
            })?;
        }
        assert_eq!(units_at_work("web", &events), ["a/U-1"]);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_switch_is_followed_from_the_next_give_out() -> Result<(), Box<dyn std::error::Error>> {
        let (package, author, mut store) = two_systems()?;

        let dir = std::env::temp_dir().join(format!("kapel-project-systemuse-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        let mut append = |event: Event| -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
            journal.append(event)?;
            Ok(read_all(&path)?.events)
        };
        let mut events = Vec::new();
        for (number, name) in (1..).zip(["p", "gone", "moved", "q"]) {
            let reg = register(number, name, ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
            events = append(registration_event(&reg, who(Role::Owner))?)?;
        }
        let switch = |project: &str, events: &[Recorded], system: &str| {
            switch_system(project, events, who(Role::Owner), system, &store).map_err(|e| format!("{e:?}"))
        };
        let given = |unit: &str, events: &[Recorded]| given_out_event("p", unit, events).ok_or("no record");
        let of = |unit: &str, events: &[Recorded]| system_of_unit("p", unit, events);

        // Given out while the project has no system.
        assert_eq!(given_out_event("p", "U-0", &events), None);
        events = append(switch("p", &events, "web")?)?;
        let record = given("U-1", &events)?;
        assert_eq!((record.seq, record.kind.as_str()), (0, "unit_given_out"));
        assert_eq!((record.project.as_str(), record.unit.as_deref()), ("p", Some("U-1")));
        assert_eq!(record.who.role, Role::Program);
        assert_eq!(record.data, Some(json!({"system": "web"})));
        events = append(record.clone())?;
        // A switch after the give-out keeps the old system; the next give-out gets the new one.
        events = append(switch("p", &events, "docs")?)?;
        assert_eq!(of("U-1", &events).as_deref(), Some("web"));
        events = append(given("U-2", &events)?)?;
        assert_eq!(of("U-1", &events).as_deref(), Some("web"));
        assert_eq!(of("U-2", &events).as_deref(), Some("docs"));
        assert_eq!(of("U-0", &events), None);
        // Another project, another role, another kind and a blank name are ignored.
        let forged = Event {
            data: Some(json!({"system": "forged"})),
            ..record
        };
        append(Event {
            project: "q".into(),
            ..forged.clone()
        })?;
        for role in [Role::Owner, Role::Center, Role::Executor] {
            append(Event {
                who: who(role),
                ..forged.clone()
            })?;
        }
        append(Event {
            kind: "other".into(),
            ..forged.clone()
        })?;
        events = append(Event {
            data: Some(json!({"system": " "})),
            ..forged
        })?;
        assert_eq!(of("U-1", &events).as_deref(), Some("web"));
        // Given out anew.
        events = append(given("U-1", &events)?)?;
        assert_eq!(of("U-1", &events).as_deref(), Some("docs"));

        for (project, system) in [("gone", "web"), ("moved", "web"), ("q", "web")] {
            events = append(switch(project, &events, system)?)?;
        }
        events = append(switch("moved", &events, "docs")?)?;
        events = append(archive_project("gone", &events, who(Role::Owner)).map_err(|e| format!("{e:?}"))?)?;
        assert_eq!(users_of("docs", &events), ["p", "moved"]);

        let users = users_of("web", &events);
        assert_eq!(users, ["q"]);
        let next = switch("q", &events, "docs")?;
        let refused = store.archive("web", &users, &author);
        assert_eq!(refused, Err(ArchiveError::InUse(vec!["q".into()])));
        events = append(next)?;
        let users = users_of("web", &events);
        assert!(store.archive("web", &users, &author).is_ok());
        // The archived project is still on "web": it returns only after a switch (R-136).
        let back = |events: &[Recorded], store: &SystemStore| return_project("gone", events, who(Role::Owner), store);
        assert_eq!(back(&events, &store), Err(ReturnError::SystemArchived("web".into())));
        assert!(back(&events, &SystemStore::default()).is_ok());
        let moved = switch_system("gone", &events, who(Role::Owner), "docs", &store).map_err(|e| format!("{e:?}"))?;
        events = append(moved)?;
        events = append(back(&events, &store).map_err(|e| format!("{e:?}"))?)?;
        assert_eq!(users_of("docs", &events), ["p", "gone", "moved", "q"]);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
