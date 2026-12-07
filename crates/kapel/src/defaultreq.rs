//! Default system content of the requirements group: the nine characteristics as topics (R-156).

use kapel_env::class::{Class, Element, ElementKind, Topic};

/// Data files: id, text.
const DATA: &[(&str, &str)] = &[
    (
        "data-topics-requirements",
        include_str!("../../../templates/default-system/data/topics-requirements.toml"),
    ),
    (
        "data-wording-en",
        include_str!("../../../templates/default-system/data/wording-en.toml"),
    ),
    (
        "data-wording-en-rust",
        include_str!("../../../templates/default-system/data/wording-en-rust.toml"),
    ),
    (
        "data-wording-en-typescript",
        include_str!("../../../templates/default-system/data/wording-en-typescript.toml"),
    ),
    (
        "data-wording-en-python",
        include_str!("../../../templates/default-system/data/wording-en-python.toml"),
    ),
    (
        "data-testmark-rust",
        include_str!("../../../templates/default-system/data/testmark-rust.toml"),
    ),
    (
        "data-testmark-typescript",
        include_str!("../../../templates/default-system/data/testmark-typescript.toml"),
    ),
    (
        "data-testmark-python",
        include_str!("../../../templates/default-system/data/testmark-python.toml"),
    ),
    ("data-wording-ru", include_str!("../../../locales/wording/ru.toml")),
];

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
    use kapel_env::datadecl::{parse_test_mark, parse_topics, parse_wording};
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

    #[test]
    fn the_wording_elements_parse_with_their_stacks() -> Result<(), String> {
        let all = elements();
        for (id, stack) in [
            ("data-wording-en", None),
            ("data-wording-en-rust", Some("rust")),
            ("data-wording-en-typescript", Some("typescript")),
            ("data-wording-en-python", Some("python")),
        ] {
            let e = all.iter().find(|e| e.id == id).ok_or(id)?;
            let spec = parse_wording(&e.text).map_err(|x| format!("{x:?}"))?;
            assert_eq!((spec.language.as_str(), spec.stack.as_deref()), ("english", stack));
            assert!(stack.is_none() || spec.how.len() >= 8);
        }
        Ok(())
    }

    #[test]
    fn the_english_lists_equal_the_built_in_lists() -> Result<(), String> {
        let all = elements();
        let e = all.iter().find(|e| e.id == "data-wording-en").ok_or("no element")?;
        let spec = parse_wording(&e.text).map_err(|x| format!("{x:?}"))?;
        assert_eq!(spec.vague, kapel_reqs::wording::VAGUE);
        assert_eq!(spec.how, kapel_reqs::wording::HOW_DEFAULT);
        Ok(())
    }

    #[test]
    fn the_russian_lists_parse_and_the_default_language_is_the_project_one() -> Result<(), String> {
        let all = elements();
        let e = all.iter().find(|e| e.id == "data-wording-ru").ok_or("no element")?;
        let spec = parse_wording(&e.text).map_err(|x| format!("{x:?}"))?;
        assert_eq!(spec.language, "russian");
        assert!(spec.vague.len() >= 20 && spec.how.len() >= 5);
        let setting = crate::defaultsystem::elements();
        let s = setting
            .iter()
            .find(|e| e.id == "req_wording_language")
            .ok_or("no setting")?;
        let d = parse_declaration(&s.text).map_err(|x| format!("{x:?}"))?;
        assert_eq!(d.default, Value::Words(vec!["project".into()]));
        Ok(())
    }

    #[test]
    fn the_test_mark_elements_parse_with_their_extensions() -> Result<(), String> {
        let all = elements();
        for (language, extensions) in [
            ("rust", vec!["rs"]),
            ("typescript", vec!["ts", "tsx", "js", "jsx"]),
            ("python", vec!["py"]),
        ] {
            let id = format!("data-testmark-{language}");
            let e = all.iter().find(|e| e.id == id).ok_or(id)?;
            let spec = parse_test_mark(&e.text).map_err(|x| format!("{x:?}"))?;
            assert_eq!((spec.language.as_str(), spec.marker.as_str()), (language, "covers:"));
            assert_eq!(spec.extensions, extensions);
        }
        Ok(())
    }
}
