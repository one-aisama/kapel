//! The content of the default system (R-155): its settings, norms and rules, read from templates/default-system.

use kapel_env::class::{Class, Element, ElementKind, Topic};

/// Settings: name, class, declaration text.
const SETTINGS: &[(&str, Class, &str)] = &[(
    "req_characteristics",
    Class::Quality,
    include_str!("../../../templates/default-system/settings/req_characteristics.toml"),
)];

/// Norms: name, norm text.
const NORMS: &[(&str, &str)] = &[];

/// Rules: id, class, text.
const RULES: &[(&str, Class, &str)] = &[];

fn element(id: String, kind: ElementKind, class: Class, text: &str) -> Element {
    Element {
        id,
        kind,
        class,
        topic: Topic::Other,
        enabled: true,
        text: text.to_string(),
    }
}

/// The elements of the default system: its settings, then its norms, then its rules.
pub fn elements() -> Vec<Element> {
    let settings = SETTINGS
        .iter()
        .map(|(name, class, text)| element(name.to_string(), ElementKind::Setting, *class, text));
    let norms = NORMS
        .iter()
        .map(|(name, text)| element(format!("norm-{name}"), ElementKind::Norm, Class::Quality, text));
    let rules = RULES
        .iter()
        .map(|(id, class, text)| element(id.to_string(), ElementKind::Rule, *class, text));
    settings.chain(norms).chain(rules).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::declared::parse_declaration;

    #[test]
    fn setting_ids_equal_their_declared_names() -> Result<(), String> {
        for e in elements().iter().filter(|e| e.kind == ElementKind::Setting) {
            let declared = parse_declaration(&e.text).map_err(|x| format!("{}: {x:?}", e.id))?;
            assert_eq!(declared.name, e.id);
        }
        Ok(())
    }
}
