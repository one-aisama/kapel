//! Registration of a project in the common journal, with the default environment package (R-108).

use kapel_env::class::{Class, Element, ElementKind, Topic};
use kapel_env::package::{Package, Version};
use kapel_journal::{Event, Recorded, Who};
use kapel_project::card::{ProjectKind, Registration};
use kapel_project::registry::{register_next, registration_event, registry};

/// The environment package of a project that has chosen no system: a rule per general code rule, no docs.
pub fn default_package() -> Result<Package, String> {
    let rules = kapel_env::generalrules::general_code_rules().map_err(|e| format!("the general code rules: {e:?}"))?;
    let elements = rules.rules().iter().map(|rule| Element {
        id: rule.id.clone(),
        kind: ElementKind::Rule,
        class: Class::Quality,
        topic: Topic::Other,
        enabled: true,
        text: rule.text.clone(),
    });
    Ok(Package {
        version: Version(1),
        elements: elements.collect(),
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
        assert_eq!((package.version, package.docs.len()), (Version(1), 0));
        Ok(())
    }

    #[test]
    fn every_element_of_the_default_package_is_a_rule() -> Result<(), String> {
        let elements = default_package()?.elements;
        assert!(!elements.is_empty());
        assert!(elements.iter().all(|e| e.kind == ElementKind::Rule));
        Ok(())
    }
}
