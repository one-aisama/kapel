//! The declared languages of a project whose types nothing checks, for the card (R-146).

use kapel_code::signsdata::{LanguageSigns, parse_signs};
use kapel_env::class::ElementKind;
use kapel_journal::Recorded;
use kapel_project::localproject::DeclaredSign;
use kapel_project::projectsystem::current_system;
use kapel_wire::systemword::systems_from_journal;

/// The declared languages whose signs list no type widening and for whose extensions the project declares no type sign.
/// A language without any signs is not checked either.
pub fn types_not_checked(languages: &[String], signs: &[LanguageSigns], declared: &[DeclaredSign]) -> Vec<String> {
    let checked = |language: &str| {
        let mut own = signs.iter().filter(|s| s.language.eq_ignore_ascii_case(language));
        own.any(|s| {
            let named = |sign: &DeclaredSign| s.extensions.iter().any(|e| e.eq_ignore_ascii_case(&sign.extension));
            !s.type_widening.is_empty() || declared.iter().any(named)
        })
    };
    languages
        .iter()
        .filter(|language| !checked(language))
        .cloned()
        .collect()
}

/// The signs of the enabled signs elements of the project's current system.
pub fn system_signs(project: &str, events: &[Recorded]) -> Vec<LanguageSigns> {
    let store = systems_from_journal(events).ok();
    let entry = current_system(project, events).and_then(|name| store?.get(&name).cloned());
    let elements = entry.map(|entry| entry.system().package.elements.clone());
    let elements = elements.unwrap_or_default();
    let signs = elements.iter().filter(|e| e.kind == ElementKind::Signs && e.enabled);
    signs.filter_map(|e| parse_signs(&e.text).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::types_not_checked;
    use kapel_code::signsdata::{LanguageSigns, builtin_rust};
    use kapel_project::localproject::DeclaredSign;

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
        let lines = types_not_checked(&languages, &[builtin_rust(), typescript()], &[]);
        assert_eq!(lines, vec!["rust".to_owned()]);
    }

    #[test]
    fn a_language_without_signs_is_named_and_none_declared_gives_nothing() {
        assert_eq!(types_not_checked(&["go".to_owned()], &[], &[]), vec!["go".to_owned()]);
        assert!(types_not_checked(&[], &[builtin_rust()], &[]).is_empty());
    }

    #[test]
    fn a_declared_type_sign_for_the_extension_counts_as_checked() {
        let sign = |extension: &str| DeclaredSign {
            extension: extension.into(),
            pattern: "Box<dyn Any>".into(),
        };
        let rust = ["rust".to_owned()];
        assert!(types_not_checked(&rust, &[builtin_rust()], &[sign("rs")]).is_empty());
        assert_eq!(types_not_checked(&rust, &[builtin_rust()], &[sign("ts")]), rust);
    }
}
