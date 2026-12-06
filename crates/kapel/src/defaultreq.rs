//! Default system content of the requirements group: the nine characteristics as topics (R-156).

use kapel_env::class::{Class, Element, ElementKind, Topic};

/// Data files: id, text.
const DATA: &[(&str, &str)] = &[(
    "data-topics-requirements",
    include_str!("../../../templates/default-system/data/topics-requirements.toml"),
)];

/// The Data elements of the requirements group.
pub fn elements() -> Vec<Element> {
    DATA.iter()
        .map(|(id, text)| Element {
            id: id.to_string(),
            kind: ElementKind::Data,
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
    use kapel_env::datadecl::parse_topics;
    use kapel_env::declared::{Value, parse_declaration};

    #[test]
    fn the_element_parses_to_nine_topics() -> Result<(), String> {
        let all = elements();
        let e = all.first().ok_or("no element")?;
        assert_eq!(
            (e.id.as_str(), e.kind, e.class, e.enabled),
            ("data-topics-requirements", ElementKind::Data, Class::Quality, true)
        );
        let topics = parse_topics(&e.text).map_err(|x| format!("{x:?}"))?;
        assert_eq!(topics.len(), 9);
        assert!(
            topics
                .iter()
                .any(|t| t.name == "performance efficiency" && t.aliases.contains(&"speed".to_string()))
        );
        Ok(())
    }

    #[test]
    fn the_characteristics_setting_is_on_by_default() -> Result<(), String> {
        let all = crate::defaultsystem::elements();
        let e = all.iter().find(|e| e.id == "req_characteristics").ok_or("no setting")?;
        let d = parse_declaration(&e.text).map_err(|x| format!("{x:?}"))?;
        assert_eq!(d.default, Value::Text("on".into()));
        Ok(())
    }
}
