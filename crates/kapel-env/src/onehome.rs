//! One rule, one place: finds duplicated and contradicting rules (R-086).

use std::fmt;

/// A rule or a number as written in one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedText {
    /// File or source name.
    pub place: String,
    pub id: String,
    pub text: String,
}

/// What is wrong with a pair of rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingKind {
    Duplicate,
    Contradiction,
}

/// The place and id of one rule of a pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleAt {
    pub place: String,
    pub id: String,
}

/// One offending pair, the earlier rule first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub kind: FindingKind,
    pub first: RuleAt,
    pub second: RuleAt,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.kind {
            FindingKind::Duplicate => "duplicate",
            FindingKind::Contradiction => "contradiction",
        };
        let Self { first, second, .. } = self;
        write!(
            f,
            "{kind}: rule {} in {} and rule {} in {}",
            first.id, first.place, second.id, second.place
        )
    }
}

/// Lowercase, single spaces, no trailing sentence punctuation (a sign such as `%` stays).
fn normalize(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words
        .join(" ")
        .to_lowercase()
        .trim_end_matches([' ', '.', ',', ';', ':', '!', '?', '…'])
        .to_string()
}

/// Every run of digits becomes one NUL, which rule text does not hold.
fn mask_numbers(text: &str) -> String {
    let mut masked = String::new();
    let mut in_number = false;
    for c in text.chars() {
        let digit = c.is_ascii_digit();
        if !digit {
            masked.push(c);
        } else if !in_number {
            masked.push('\0');
        }
        in_number = digit;
    }
    masked
}

/// One finding for each offending pair, ordered by the first rule, then by the second.
pub fn find(rules: &[PlacedText]) -> Vec<Finding> {
    let forms: Vec<(&PlacedText, String, String)> = rules
        .iter()
        .map(|rule| {
            let text = normalize(&rule.text);
            let masked = mask_numbers(&text);
            (rule, text, masked)
        })
        .collect();
    let at = |rule: &PlacedText| RuleAt {
        place: rule.place.clone(),
        id: rule.id.clone(),
    };
    let mut findings = Vec::new();
    for (index, (first, text, masked)) in forms.iter().enumerate() {
        for (second, other_text, other_masked) in forms.iter().skip(index + 1) {
            let kind = if text == other_text {
                FindingKind::Duplicate
            } else if first.id == second.id || masked == other_masked {
                FindingKind::Contradiction
            } else {
                continue;
            };
            findings.push(Finding {
                kind,
                first: at(first),
                second: at(second),
            });
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(rules: &[(&str, &str, &str)]) -> Vec<String> {
        let rules: Vec<PlacedText> = rules
            .iter()
            .map(|&(place, id, text)| PlacedText {
                place: place.to_string(),
                id: id.to_string(),
                text: text.to_string(),
            })
            .collect();
        find(&rules).iter().map(Finding::to_string).collect()
    }

    #[test]
    fn same_rule_in_two_files_names_both_places() {
        let rules = [("a.md", "R-1", "Commit often"), ("b.md", "R-2", "Commit often")];
        assert_eq!(found(&rules), ["duplicate: rule R-1 in a.md and rule R-2 in b.md"]);
        let rules = [rules[0], ("c.md", "R-1", "Commit often")];
        assert_eq!(found(&rules), ["duplicate: rule R-1 in a.md and rule R-1 in c.md"]);
    }

    #[test]
    fn differing_number_or_same_id_is_a_contradiction() {
        let rules = [
            ("a.md", "A", "At most 200 lines, 3 tries"),
            ("b.md", "B", "At most 150 lines, 3 tries"),
            ("c.md", "A", "Keep it short"),
        ];
        let expected = [
            "contradiction: rule A in a.md and rule B in b.md",
            "contradiction: rule A in a.md and rule A in c.md",
        ];
        assert_eq!(found(&rules), expected);
    }

    #[test]
    fn unrelated_rules_give_nothing() {
        let rules = [
            ("a.md", "A", "At most 200 lines"),
            ("b.md", "B", "At most 3 tries"),
            ("b.md", "C", "At most # lines"),
        ];
        assert_eq!(found(&rules), Vec::<String>::new());
    }

    #[test]
    fn case_and_spacing_do_not_hide_a_duplicate() {
        let rules = [("a.md", "A", "Commit  Often."), ("b.md", "B", " commit\n\toften !")];
        assert_eq!(found(&rules), ["duplicate: rule A in a.md and rule B in b.md"]);
    }
}
