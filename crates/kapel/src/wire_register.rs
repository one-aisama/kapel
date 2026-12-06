//! Registration of a project in the common journal, with the default environment package (R-108).

use crate::defaultsystem::elements;
use kapel_core::core::Core;
use kapel_env::class::{Class, Element, ElementKind, Topic};
use kapel_env::package::{Package, Version};
use kapel_journal::{Event, Recorded, Who};
use kapel_project::card::{ProjectKind, Registration};
use kapel_project::projectsystem::current_system;
use kapel_project::registry::{register_next, registration_event, registry};
use kapel_system::shipped::DEFAULT_SYSTEM;
use kapel_wire::projectlife::switch_project_system;
use kapel_wire::systemword::systems_from_journal;

/// The environment package of a project that has chosen no system: the general code rules, then the default system content, no docs.
pub fn default_package() -> Result<Package, String> {
    let rules = kapel_env::generalrules::general_code_rules().map_err(|e| format!("the general code rules: {e:?}"))?;
    let general = rules.rules().iter().map(|rule| Element {
        id: rule.id.clone(),
        kind: ElementKind::Rule,
        class: if rule.id.starts_with("sec-") {
            Class::Security
        } else {
            Class::Quality
        },
        topic: Topic::Other,
        enabled: true,
        text: rule.text.clone(),
    });
    Ok(Package {
        version: Version(2),
        elements: general.chain(elements()).collect(),
        docs: Vec::new(),
    })
}

/// The registration of `name` and its event, not yet recorded; `None` when `name` is already registered.
pub fn register_event(
    events: &[Recorded],
    name: &str,
    kind: ProjectKind,
    who: Who,
) -> Result<Option<(Registration, Event)>, String> {
    let existing = registry(events);
    if existing.iter().any(|old| old.card.name == name) {
        return Ok(None);
    }
    let registration = register_next(&existing, name, kind, &default_package()?)
        .map_err(|e| format!("the registration of {name}: {e:?}"))?;
    let event = registration_event(&registration, who).map_err(|e| format!("the registration event: {e}"))?;
    Ok(Some((registration, event)))
}

/// Gives the registered project `name` the default system (R-155) unless it already has a system;
/// a journal without the default system records nothing.
pub fn record_default_system(core: &mut Core, name: &str, who: Who) -> Result<(), String> {
    let events = core.events_after(0);
    if current_system(name, events).is_some() {
        return Ok(());
    }
    let store = systems_from_journal(events).map_err(|e| format!("the systems of the journal: {e:?}"))?;
    if store.get(DEFAULT_SYSTEM).is_none_or(|entry| entry.is_archived()) {
        return Ok(());
    }
    switch_project_system(core, name, who, DEFAULT_SYSTEM).map_err(|e| format!("the default system of {name}: {e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_model::Role;
    use kapel_system::record::Author;
    use kapel_wire::systemword::{Asked, create_system};

    #[test]
    fn the_default_package_is_valid() -> Result<(), String> {
        let package = default_package()?;
        assert_eq!(package.validate(), Ok(()));
        assert_eq!((package.version, package.docs.len()), (Version(2), 0));
        Ok(())
    }

    #[test]
    fn the_sec_rules_are_security_and_the_other_general_rules_quality() -> Result<(), String> {
        let general = kapel_env::generalrules::general_code_rules().map_err(|e| format!("{e:?}"))?;
        let elements = default_package()?.elements;
        let class_of = |id: &str| elements.iter().find(|e| e.id == id).map(|e| e.class);
        assert_eq!(class_of("sec-secrets"), Some(Class::Security));
        for rule in general.rules() {
            let want = if rule.id.starts_with("sec-") {
                Class::Security
            } else {
                Class::Quality
            };
            assert_eq!(class_of(&rule.id), Some(want), "{}", rule.id);
        }
        assert_eq!(default_package()?.validate(), Ok(()));
        Ok(())
    }

    #[test]
    fn the_rules_are_the_general_rules_and_the_others_settings_checks_and_norms() -> Result<(), String> {
        let general = kapel_env::generalrules::general_code_rules().map_err(|e| format!("{e:?}"))?;
        let elements = default_package()?.elements;
        let rules = elements.iter().filter(|e| e.kind == ElementKind::Rule);
        let own = crate::defaultsystem::elements()
            .iter()
            .filter(|e| e.kind == ElementKind::Rule)
            .count();
        assert_eq!(rules.count(), general.rules().len() + own);
        let mut others = elements.iter().filter(|e| e.kind != ElementKind::Rule);
        assert!(others.clone().count() > 0);
        assert!(others.all(|e| matches!(
            e.kind,
            ElementKind::Setting | ElementKind::Check | ElementKind::Norm | ElementKind::Data | ElementKind::Signs
        )));
        Ok(())
    }

    #[test]
    fn the_registered_project_card_holds_the_settings() -> Result<(), String> {
        let who: Who = serde_json::from_value(serde_json::json!({"role": "owner"})).map_err(|e| e.to_string())?;
        let registration = register_event(&[], "demo", ProjectKind::New, who)?
            .ok_or("registered twice")?
            .0;
        assert_eq!(registration.card.package, Version(2));
        assert!(
            registration
                .package
                .elements
                .iter()
                .any(|e| e.id == "req_characteristics")
        );
        Ok(())
    }

    fn owner() -> Who {
        Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        }
    }

    /// A journal with the default system and the registered project "demo".
    fn registered(dir: &TestDir) -> Result<Core, Box<dyn std::error::Error>> {
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, owner())?;
        core.record(registered.ok_or("registered twice")?.1)?;
        Ok(core)
    }

    #[test]
    fn a_project_without_a_system_gets_the_default_one_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-wire-register", "default")?;
        let mut core = registered(&dir)?;
        assert_eq!(current_system("demo", core.events_after(0)), None);
        record_default_system(&mut core, "demo", owner())?;
        assert_eq!(
            current_system("demo", core.events_after(0)).as_deref(),
            Some(DEFAULT_SYSTEM)
        );
        let count = core.events_after(0).len();
        record_default_system(&mut core, "demo", owner())?;
        assert_eq!(core.events_after(0).len(), count);
        Ok(())
    }

    #[test]
    fn a_project_on_another_system_keeps_it() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-wire-register", "other")?;
        let mut core = registered(&dir)?;
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let mut system = store.get(DEFAULT_SYSTEM).ok_or("no default system")?.system().clone();
        system.name = "web".into();
        let author = Author::new(Who {
            role: Role::Center,
            session: Some("s1".into()),
            ..owner()
        })
        .map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "demo",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        switch_project_system(&mut core, "demo", owner(), "web").map_err(|e| format!("{e:?}"))?;
        record_default_system(&mut core, "demo", owner())?;
        assert_eq!(current_system("demo", core.events_after(0)).as_deref(), Some("web"));
        Ok(())
    }
}
