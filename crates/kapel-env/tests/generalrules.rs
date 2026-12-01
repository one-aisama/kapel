//! The general code rules fit the rules core and name no project, machine or person (R-095, R-085).

use kapel_env::codeprompt::prompt_section;
use kapel_env::generalrules::{GeneralRulesError, general_code_rules};
use kapel_env::rulescore::check_core;

/// The only words that may hold an uppercase letter past the first word of a text.
const ALLOWED_CAPITALS: [&str; 6] = ["API", "SQL", "CORS", "SSRF", "httpOnly", "localStorage"];

/// Words after the first that hold an uppercase letter and are not allowed.
fn unlisted_capitals(text: &str) -> Vec<&str> {
    text.split_whitespace()
        .skip(1)
        .map(|word| word.trim_matches(|c: char| c.is_ascii_punctuation()))
        .map(|word| word.split_once('\'').map_or(word, |(stem, _)| stem))
        .filter(|word| word.chars().any(char::is_uppercase))
        .filter(|word| !ALLOWED_CAPITALS.contains(word))
        .collect()
}

#[test]
fn prompt_section_leaves_room_in_the_rules_core() -> Result<(), GeneralRulesError> {
    let section = prompt_section(&general_code_rules()?);
    assert!(section.is_some_and(|s| !check_core(&[&s], 125).is_red()));
    Ok(())
}

#[test]
fn every_rule_text_is_one_line() -> Result<(), GeneralRulesError> {
    for rule in general_code_rules()?.rules() {
        assert!(!rule.text.contains(['\n', '\r']), "{}", rule.id);
    }
    Ok(())
}

#[test]
fn every_id_holds_only_lowercase_letters_digits_and_hyphens() -> Result<(), GeneralRulesError> {
    for rule in general_code_rules()?.rules() {
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        assert!(rule.id.chars().all(plain), "{}", rule.id);
    }
    Ok(())
}

#[test]
fn no_text_holds_the_shape_of_a_path_address_version_or_domain() -> Result<(), GeneralRulesError> {
    for rule in general_code_rules()?.rules() {
        let (id, text) = (&rule.id, rule.text.as_bytes());
        assert!(rule.text.is_ascii(), "{id}");
        assert!(!rule.text.contains(['/', '\\', '@', '~']), "{id}");
        let dotted_digits = |w: &[u8]| w[0].is_ascii_digit() && w[1] == b'.' && w[2].is_ascii_digit();
        assert!(!text.windows(3).any(dotted_digits), "{id}");
        let dot_then_letter = |w: &[u8]| w[0] == b'.' && w[1].is_ascii_alphabetic();
        assert!(!text.windows(2).any(dot_then_letter), "{id}");
    }
    Ok(())
}

#[test]
fn no_text_holds_an_unlisted_capitalized_word() -> Result<(), GeneralRulesError> {
    for rule in general_code_rules()?.rules() {
        assert_eq!(unlisted_capitals(&rule.text), Vec::<&str>::new(), "{}", rule.id);
    }
    Ok(())
}

#[test]
fn name_check_flags_a_made_up_capitalized_name() {
    let text = "Ask about the API of (Zorblat's) service.";
    assert_eq!(unlisted_capitals(text), ["Zorblat"]);
}
