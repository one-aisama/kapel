//! The recorded facts of a project that the defaults of declared settings depend on (R-144).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_env::declared::Fact;
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::registry::registry;
use serde_json::{Value as Json, json};

const FACT: &str = "project_fact";
pub const NETWORKED: &str = "networked";
pub const USER_INTERFACE: &str = "user_interface";

/// Records whether the project serves a network or stores user data.
pub fn record_networked(core: &mut Core, project: &str, role: Role, value: bool) -> Result<(), CoreError> {
    core.record(fact_event(project, role, NETWORKED, value))?;
    Ok(())
}

/// The event that records a yes or no fact of a project.
pub fn fact_event(project: &str, role: Role, fact: &str, value: bool) -> Event {
    draft_in(project, FACT, role, None, json!({"fact": fact, "value": value}))
}

/// The latest recorded value of the fact of the project; `None` when it was never recorded.
pub fn recorded_fact(events: &[Recorded], project: &str, fact: &str) -> Option<bool> {
    let own = events.iter().rev().map(Recorded::event);
    let mut own = own.filter(|e| e.kind == FACT && e.project == project);
    own.find_map(|e| {
        let data = e.data.as_ref()?;
        (data.get("fact").and_then(Json::as_str) == Some(fact)).then(|| data.get("value")?.as_bool())?
    })
}

/// New or existing from the registration, networked from the latest recorded fact.
pub fn project_facts(events: &[Recorded], project: &str) -> Vec<Fact> {
    let registered = registry(events).into_iter().find(|r| r.card.name == project);
    let kind = registered.map(|r| match r.card.kind {
        ProjectKind::New => Fact::New,
        ProjectKind::Existing => Fact::Existing,
    });
    let networked = recorded_fact(events, project, NETWORKED);
    kind.into_iter()
        .chain((networked == Some(true)).then_some(Fact::Networked))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_project::card::register;
    use kapel_project::registry::registration_event;

    #[test]
    fn facts_come_from_the_registration_and_the_latest_record() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("declaredfacts", "facts")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let element = Element {
            id: "a".into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "x".into(),
        };
        let package = Package {
            version: Version(1),
            elements: vec![element],
            docs: vec![],
        };
        for (number, name, kind) in [(1, "p", ProjectKind::New), (2, "q", ProjectKind::Existing)] {
            let card = register(number, name, kind, &package).map_err(|e| format!("{e:?}"))?;
            let who = Who {
                role: Role::Owner,
                session: None,
                env: None,
                model: None,
            };
            core.record(registration_event(&card, who)?)?;
        }
        let facts = |core: &Core, project| project_facts(core.events_after(0), project);
        assert_eq!(facts(&core, "p"), [Fact::New]);
        assert_eq!(facts(&core, "q"), [Fact::Existing]);
        assert_eq!(facts(&core, "unregistered"), []);
        record_networked(&mut core, "p", Role::Owner, true)?;
        assert_eq!(facts(&core, "p"), [Fact::New, Fact::Networked]);
        assert_eq!(facts(&core, "q"), [Fact::Existing]);
        record_networked(&mut core, "p", Role::Owner, false)?;
        assert_eq!(facts(&core, "p"), [Fact::New]);
        record_networked(&mut core, "q", Role::Center, true)?;
        let last = core.events_after(0).last().map(Recorded::event);
        let last = last.map(|e| (e.kind.as_str(), e.who.role, e.data.clone()));
        let data = json!({"fact": "networked", "value": true});
        assert_eq!(last, Some(("project_fact", Role::Center, Some(data))));
        let other = json!({"fact": "other", "value": false});
        core.record(draft_in("q", FACT, Role::Center, None, other))?;
        drop(core);
        let core = Core::open(&path)?;
        assert_eq!(facts(&core, "q"), [Fact::Existing, Fact::Networked]);
        Ok(())
    }
}
