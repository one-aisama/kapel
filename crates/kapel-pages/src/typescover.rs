//! The declared languages of a project whose system has no type signs, as card lines (R-146).

use kapel_code::signsdata::LanguageSigns;

/// One line "types not checked: <language>" for each declared language whose signs list no type widening.
/// A language without any signs is not checked either.
pub fn types_not_checked(languages: &[String], signs: &[LanguageSigns]) -> Vec<String> {
    let checked = |language: &str| {
        signs
            .iter()
            .any(|s| s.language.eq_ignore_ascii_case(language) && !s.type_widening.is_empty())
    };
    languages
        .iter()
        .filter(|language| !checked(language))
        .map(|language| format!("types not checked: {language}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::types_not_checked;
    use kapel_code::signsdata::{LanguageSigns, builtin_rust};

    fn typescript() -> LanguageSigns {
        LanguageSigns {
            language: "typescript".into(),
            extensions: vec!["ts".into()],
            type_widening: vec!["any".into()],
            ..builtin_rust()
        }
    }

    #[test]
    fn rust_without_type_signs_is_named_and_typescript_is_not() {
        let languages = vec!["rust".to_owned(), "typescript".to_owned()];
        let lines = types_not_checked(&languages, &[builtin_rust(), typescript()]);
        assert_eq!(lines, vec!["types not checked: rust".to_owned()]);
    }

    #[test]
    fn a_language_without_signs_is_named_and_none_declared_gives_nothing() {
        assert_eq!(
            types_not_checked(&["go".to_owned()], &[]),
            vec!["types not checked: go".to_owned()]
        );
        assert!(types_not_checked(&[], &[builtin_rust()]).is_empty());
    }
}
