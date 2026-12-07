//! The declared languages of a project that have no test signs (R-146).

/// The declared `languages` that no name in `signed` matches, compared without case, sorted, each once.
pub fn missing_test_signs(languages: &[String], signed: &[String]) -> Vec<String> {
    let mut missing: Vec<String> = languages
        .iter()
        .filter(|language| !signed.iter().any(|name| name.eq_ignore_ascii_case(language)))
        .cloned()
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_declared_language_without_signs_is_missing_and_the_case_does_not_matter() {
        let signed = names(&["Rust", "python"]);
        assert_eq!(
            missing_test_signs(&names(&["RUST", "Python"]), &signed),
            Vec::<String>::new()
        );
        assert_eq!(
            missing_test_signs(&names(&["go", "rust", "c", "go"]), &signed),
            names(&["c", "go"])
        );
        assert_eq!(missing_test_signs(&names(&["go"]), &[]), names(&["go"]));
        assert!(missing_test_signs(&[], &signed).is_empty());
    }
}
