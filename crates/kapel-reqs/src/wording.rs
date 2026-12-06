//! Check the wording of a requirement: no deferred or vague words, and no 'how' in What (R-025).

use crate::doc::Block;
use crate::form::Finding;

/// The default deferred phrasings and vague words, the list of `tools/req_check.py`.
pub const VAGUE: &[&str] = &[
    "clarify later",
    "tbd",
    "todo",
    "etc.",
    "etc",
    "and so on",
    "and so forth",
    "where possible",
    "if needed",
    "as needed",
    "if necessary",
    "as necessary",
    "somewhere",
    "within reason",
    "depending on the situation",
    "appropriate",
    "quickly",
    "conveniently",
    "easily",
    "sufficient",
    "optimal",
    "as much as possible",
    "some of",
];

/// Default words that name code or a library when quoted in What.
pub const HOW_DEFAULT: &[&str] = &["fn", "struct", "impl", "crate", "tokio", "serde", "cargo", "ratatui"];

/// Add the wording findings of one requirement block; `vague` is matched ignoring case.
pub(crate) fn check(block: &Block, vague: &[&str], how: &[&str], findings: &mut Vec<Finding>) {
    let text = block.text.to_lowercase();
    for word in vague {
        if has_word(&text, &word.to_lowercase()) {
            let at = block.heading.clone();
            let word = (*word).to_owned();
            findings.push(Finding::VagueWord { at, word });
        }
    }
    // As in the script, every piece between two neighbouring backticks counts as quoted.
    let mut quoted: Vec<&str> = block.what.as_deref().unwrap_or_default().split('`').skip(1).collect();
    quoted.pop();
    for word in how {
        if quoted.iter().any(|span| has_word(span, word)) {
            let at = block.heading.clone();
            let word = (*word).to_owned();
            findings.push(Finding::SaysHow { at, word });
        }
    }
}

/// Whether `word` occurs with no letter, digit or underscore directly before or after it.
fn has_word(text: &str, word: &str) -> bool {
    let joins = |c: char| c.is_alphanumeric() || c == '_';
    text.char_indices().any(|(at, _)| {
        let after = text[at..].strip_prefix(word);
        after.is_some_and(|rest| !rest.starts_with(joins)) && !text[..at].ends_with(joins)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::form;

    /// The report of one otherwise clean requirement with this What line.
    fn report(what: &str, vague: &[&str]) -> form::Report {
        form::check_with(
            &format!("### R-007 Name\n- What: {what}\n- Check: test\n- Source: notes\n- Origin: derived\n"),
            vague,
        )
    }

    #[test]
    fn every_default_word_is_a_hit_in_any_case() {
        for word in VAGUE {
            let found = report(&format!("a thing ({}) here", word.to_uppercase()), VAGUE).to_string();
            let line = format!("R-007: vague word '{word}'\n");
            assert!(found.contains(&line), "{found}");
        }
    }

    #[test]
    fn a_hit_outside_what_is_found() {
        let found = form::check("### R-002 Easily done\n- What: a\n- Check: b\n- Source: TBD\n- Origin: derived\n");
        let expected = "R-002: vague word 'tbd'\nR-002: vague word 'easily'\n";
        assert_eq!(found.to_string(), expected);
    }

    #[test]
    fn a_word_inside_a_longer_word_is_no_hit() {
        let found = report(
            "etcetera, todos, a_tbd, tbd2, inappropriate, handsome of `cargo_home` `fns`",
            VAGUE,
        );
        assert_eq!((found.to_string().as_str(), found.exit_code()), ("", 0));
    }

    #[test]
    fn a_phrase_is_matched_whole() {
        let found = report("Where possible, not where it is possible", VAGUE);
        assert_eq!(found.to_string(), "R-007: vague word 'where possible'\n");
        assert_eq!(found.exit_code(), 1);
    }

    #[test]
    fn a_callers_own_list_is_used() {
        let found = report("Roughly a thing, TBD", &["roughly"]);
        assert_eq!(found.to_string(), "R-007: vague word 'roughly'\n");
    }

    #[test]
    fn each_code_word_quoted_in_what_is_a_hit() {
        for word in HOW_DEFAULT {
            let found = report(&format!("run `a {word}::b` now"), VAGUE);
            let line = format!("R-007: 'What' says how: '{word}' is quoted as code\n");
            assert_eq!((found.to_string(), found.exit_code()), (line, 1));
        }
    }

    #[test]
    fn a_custom_how_word_quoted_in_what_is_a_finding() {
        let document =
            "### R-007 Name\n- What: run `a gradle b` now\n- Check: test\n- Source: notes\n- Origin: derived\n";
        let found = form::check_with_lists(document, VAGUE, &["gradle"]);
        assert_eq!(
            found.to_string(),
            "R-007: 'What' says how: 'gradle' is quoted as code\n"
        );
    }

    #[test]
    fn a_default_word_is_no_finding_when_the_list_omits_it() {
        let document = "### R-007 Name\n- What: run `cargo b` now\n- Check: test\n- Source: notes\n- Origin: derived\n";
        assert_eq!(form::check_with_lists(document, VAGUE, &["gradle"]).exit_code(), 0);
        assert_eq!(form::check_with_lists(document, VAGUE, HOW_DEFAULT).exit_code(), 1);
    }

    #[test]
    fn a_code_word_without_quotes_is_no_hit() {
        assert_eq!(report("cargo runs, one ` alone, a struct", VAGUE).exit_code(), 0);
    }

    #[test]
    fn the_repository_requirements_pass() {
        let found = form::check(include_str!("../../../docs/requirements.md"));
        assert_eq!((found.to_string().as_str(), found.exit_code()), ("", 0));
    }
}
