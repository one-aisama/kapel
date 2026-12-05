//! Registration of a project in the common journal, with the default environment package (R-108).

use crate::defaultsystem::elements;
use kapel_env::class::{Class, Element, ElementKind, Topic};
use kapel_env::package::{Package, Version};
use kapel_journal::{Event, Recorded, Who};
use kapel_project::card::{ProjectKind, Registration};
use kapel_project::registry::{register_next, registration_event, registry};

/// The environment package of a project that has chosen no system: the general code rules, then the default system content, no docs.
pub fn default_package() -> Result<Package, String> {
    let rules = kapel_env::generalrules::general_code_rules().map_err(|e| format!("the general code rules: {e:?}"))?;
    let general = rules.rules().iter().map(|rule| Element {
        id: rule.id.clone(),
        kind: ElementKind::Rule,
        class: Class::Quality,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_package_is_valid() -> Result<(), String> {
        let package = default_package()?;
        assert_eq!(package.validate(), Ok(()));
        assert_eq!((package.version, package.docs.len()), (Version(2), 0));
        Ok(())
    }

    #[test]
    fn the_rules_are_the_general_rules_and_the_others_settings_and_norms() -> Result<(), String> {
        let general = kapel_env::generalrules::general_code_rules().map_err(|e| format!("{e:?}"))?;
        let elements = default_package()?.elements;
        let rules = elements.iter().filter(|e| e.kind == ElementKind::Rule);
        assert_eq!(rules.count(), general.rules().len());
        let mut others = elements.iter().filter(|e| e.kind != ElementKind::Rule);
        assert!(others.clone().count() > 0);
        assert!(others.all(|e| matches!(e.kind, ElementKind::Setting | ElementKind::Norm)));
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
}
