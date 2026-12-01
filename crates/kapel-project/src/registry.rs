//! The "project registered" journal event and the project registry folded from the journal (R-108).

use crate::card::{ProjectKind, RegisterError, Registration, register};
use kapel_env::package::Package;
use kapel_journal::{Event, Recorded, Who};

const REGISTERED: &str = "project_registered";

/// Builds the event of a registration with `seq` 0; `Journal::append` assigns no number and writes `seq` as given.
pub fn registration_event(reg: &Registration, who: Who) -> Result<Event, serde_json::Error> {
    Ok(Event {
        seq: 0,
        kind: REGISTERED.to_string(),
        project: reg.card.name.clone(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: Some(reg.package.version.0.to_string()),
        outcome: None,
        cause: None,
        data: Some(serde_json::to_value(reg)?),
    })
}

/// Registered projects in journal order; a repeated name or number keeps the first.
pub fn registry(events: &[Recorded]) -> Vec<Registration> {
    let mut found: Vec<Registration> = Vec::new();
    for event in events.iter().map(Recorded::event) {
        if event.kind != REGISTERED {
            continue;
        }
        let Some(data) = event.data.clone() else {
            continue;
        };
        let Ok(reg) = serde_json::from_value::<Registration>(data) else {
            continue;
        };
        let repeated = found
            .iter()
            .any(|old| old.card.name == reg.card.name || old.card.number == reg.card.number);
        if !repeated {
            found.push(reg);
        }
    }
    found
}

/// Registers a project under the number after the highest existing one.
pub fn register_next(
    existing: &[Registration],
    name: &str,
    kind: ProjectKind,
    default: &Package,
) -> Result<Registration, RegisterError> {
    if existing.iter().any(|old| old.card.name == name) {
        return Err(RegisterError::DuplicateName);
    }
    let highest = existing.iter().map(|old| old.card.number).max().unwrap_or(0);
    // Past the last number this wraps to 0, which `register` refuses.
    register(highest.wrapping_add(1), name, kind, default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::Version;
    use kapel_journal::{Journal, read_all};
    use kapel_model::Role;

    #[test]
    fn two_registered_projects_are_visible_from_the_journal() -> Result<(), Box<dyn std::error::Error>> {
        let default = Package {
            version: Version(3),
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
        let first = register_next(&[], "demo", ProjectKind::New, &default).map_err(|e| format!("{e:?}"))?;
        let one = std::slice::from_ref(&first);
        let second = register_next(one, "other", ProjectKind::Existing, &default).map_err(|e| format!("{e:?}"))?;
        assert_eq!((first.card.number, second.card.number), (1, 2));
        let repeated = register_next(one, "demo", ProjectKind::New, &default);
        assert_eq!(repeated, Err(RegisterError::DuplicateName));

        let dir = std::env::temp_dir().join(format!("kapel-project-registry-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        // The repeats and the foreign or unparsable events must not change the registry.
        let mut same_name = second.clone();
        same_name.card.name = "demo".into();
        let mut same_number = first.clone();
        same_number.card.name = "third".into();
        for reg in [&first, &same_name, &same_number, &second] {
            journal.append(registration_event(reg, who.clone())?)?;
        }
        let mut foreign = registration_event(&second, who.clone())?;
        foreign.kind = "unit_started".into();
        let mut unparsable = registration_event(&second, who)?;
        unparsable.data = Some(serde_json::json!({"card": 1}));
        journal.append(foreign)?;
        journal.append(unparsable)?;
        let events = read_all(&path)?.events;
        std::fs::remove_dir_all(&dir)?;

        let stored = events.first().map(Recorded::event).ok_or("empty journal")?;
        assert_eq!(stored.kind, "project_registered");
        assert_eq!(stored.project, "demo");
        assert_eq!(stored.package_version.as_deref(), Some("3"));
        assert_eq!(stored.data.as_ref().map(|d| &d["card"]["number"]), Some(&1.into()));
        let shown = registry(&events);
        assert_eq!(shown, [first, second]);
        assert!(
            shown
                .iter()
                .all(|r| r.card.package == Version(3) && r.package == default)
        );
        Ok(())
    }
}
