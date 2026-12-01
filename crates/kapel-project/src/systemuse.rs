//! The system a unit works under, and the projects that use a system (R-135, R-136).

use crate::archive::archived;
use crate::projectsystem::current_system;
use crate::registry::registry;
use kapel_journal::{Recorded, state::STATUS_KIND};
use kapel_model::UnitStatus;
use serde::Deserialize;

/// The system the project had at the unit's latest give-out: its last move to running that came
/// from in_list, directly or through a waits_slot entered from in_list.
/// `None` when the unit was never given out or the project had no system then.
pub fn system_of_unit(project: &str, unit: &str, events: &[Recorded]) -> Option<String> {
    // True while the unit is on its way out of the list: in_list, or waiting for a place since then.
    let mut from_list = false;
    let mut given_out = None;
    for (index, event) in events.iter().map(Recorded::event).enumerate() {
        if event.kind != STATUS_KIND || event.project != project || event.unit.as_deref() != Some(unit) {
            continue;
        }
        let raw = event.data.as_ref().and_then(|data| data.get("status"));
        // A status no one knows is passed over, as the unit state fold does.
        let Some(Ok(status)) = raw.map(UnitStatus::deserialize) else {
            continue;
        };
        if from_list && status == UnitStatus::Running {
            given_out = Some(index);
        }
        from_list = status == UnitStatus::InList || (from_list && status == UnitStatus::WaitsSlot);
    }
    current_system(project, events.get(..given_out?)?)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{ArchiveError as ReturnError, archive_project, return_project};
    use crate::card::{ProjectKind, register};
    use crate::projectsystem::switch_system;
    use crate::registry::registration_event;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Event, Journal, Who, read_all};
    use kapel_model::Role;
    use kapel_system::archive::ArchiveError;
    use kapel_system::record::Author;
    use kapel_system::store::SystemStore;
    use kapel_system::system::System;
    use serde_json::json;

    #[test]
    fn a_switch_is_followed_from_the_next_give_out() -> Result<(), Box<dyn std::error::Error>> {
        let who = |role| Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        };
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
        let base = events.first().ok_or("empty journal")?.event().clone();
        let switch = |project: &str, events: &[Recorded], system: &str| {
            switch_system(project, events, who(Role::Owner), system, &store).map_err(|e| format!("{e:?}"))
        };
        let status = |unit: &str, status: &str| Event {
            kind: STATUS_KIND.into(),
            project: "p".into(),
            unit: Some(unit.into()),
            data: Some(json!({"status": status})),
            ..base.clone()
        };
        let of = |unit: &str, events: &[Recorded]| system_of_unit("p", unit, events);

        // Given out while the project has no system.
        for step in ["in_list", "running"] {
            events = append(status("U-0", step))?;
        }
        assert_eq!(of("U-0", &events), None);
        events = append(switch("p", &events, "web")?)?;
        for step in ["in_list", "running"] {
            events = append(status("U-1", step))?;
        }
        append(switch("p", &events, "docs")?)?;
        // Rework after the switch stays within the same give-out.
        for step in ["at_gate", "running"] {
            append(status("U-1", step))?;
        }
        events = append(status("U-2", "in_list"))?;
        assert_eq!(of("U-2", &events), None);
        events = append(status("U-2", "running"))?;
        assert_eq!(of("U-1", &events).as_deref(), Some("web"));
        assert_eq!(of("U-2", &events).as_deref(), Some("docs"));
        assert_eq!(system_of_unit("q", "U-1", &events), None);
        // Dropped to the list and given out anew.
        for step in ["in_list", "running"] {
            events = append(status("U-1", step))?;
        }
        assert_eq!(of("U-1", &events).as_deref(), Some("docs"));
        // A give-out that waits for a place: the switch made while it waits is followed.
        for step in ["in_list", "waits_slot"] {
            events = append(status("U-3", step))?;
        }
        append(switch("p", &events, "web")?)?;
        assert_eq!(of("U-3", &append(status("U-3", "waits_slot"))?), None);
        events = append(status("U-3", "running"))?;
        assert_eq!(of("U-3", &events).as_deref(), Some("web"));
        // A wait entered from another state is not a new give-out.
        for step in ["waits_slot", "running"] {
            events = append(status("U-1", step))?;
        }
        assert_eq!(of("U-1", &events).as_deref(), Some("docs"));
        events = append(switch("p", &events, "docs")?)?;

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
