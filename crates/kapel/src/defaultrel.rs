//! Default system content of the release group that is not a setting or a norm (R-159).

use kapel_env::class::{Class, Element, ElementKind, Topic};

/// Rules: id, text.
const RULES: &[(&str, &str)] = &[(
    "changelog-lines",
    include_str!("../../../templates/default-system/rules/changelog-lines.txt"),
)];

/// The elements of the release group beyond its settings and norms.
pub fn elements() -> Vec<Element> {
    RULES
        .iter()
        .map(|(id, text)| Element {
            id: id.to_string(),
            kind: ElementKind::Rule,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: text.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::defaultsystem;
    use kapel_env::declared::{Value, parse_declaration};

    #[test]
    fn the_changelog_rule_is_present_with_class_quality() -> Result<(), String> {
        let all = defaultsystem::elements();
        let rule = all.iter().find(|e| e.id == "changelog-lines");
        let rule = rule.ok_or("changelog-lines is missing")?;
        assert_eq!((rule.kind, rule.class), (ElementKind::Rule, Class::Quality));
        assert!(rule.text.contains("change line"));
        Ok(())
    }

    #[test]
    fn the_five_release_settings_keep_the_defaults_of_r159() -> Result<(), String> {
        let all = defaultsystem::elements();
        let expected = [
            ("version_rule", "semver"),
            ("changelog", "on"),
            ("commit_trailers", "on"),
            ("release_files", "stable"),
            ("locked_build", "on"),
        ];
        for (name, default) in expected {
            let e = all.iter().find(|e| e.id == name).ok_or(format!("{name} is missing"))?;
            let d = parse_declaration(&e.text).map_err(|x| format!("{name}: {x:?}"))?;
            assert_eq!(d.default, Value::Text(default.into()));
            assert_eq!(e.class, Class::Quality);
        }
        Ok(())
    }
}
