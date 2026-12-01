//! The system a project is built by, switched by the owner and folded from the journal (R-135).

use crate::registry::registry;
use kapel_journal::Recorded;
use kapel_model::Role;
use serde_json::Value;

/// The kind of the event of a switch, with data `{system, from}`.
pub const SWITCHED: &str = "project_system_switched";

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{ProjectKind, register};
    use crate::registry::registration_event;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Event, Journal, Who, read_all};
    use serde_json::json;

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
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
