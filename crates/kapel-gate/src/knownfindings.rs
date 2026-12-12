//! Known findings of checks, counted by check, path and rule without line numbers (R-112).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::lintoutput::LintFinding;
use crate::place::{Finding, Place, findings};

/// What a finding is recognised by.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub check: String,
    pub path: String,
    pub rule: String,
}

/// One row of the flat list: a key and how often it is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub check: String,
    pub path: String,
    pub rule: String,
    pub count: u32,
}

/// What the output of a check holds beyond the known findings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Judgement {
    /// The output has no finding line, so nothing says that its failure is known.
    NotJudgeable,
    /// The findings that are not covered, in order; empty when all are known.
    New(Vec<Finding>),
}

/// The key of a finding; none when the finding is not about the code.
fn key_of(check: &str, finding: &Finding) -> Option<Key> {
    let path = match &finding.place {
        Place::Line { file, .. } | Place::File(file) => file,
        Place::Package(name) => name,
        Place::Unknown => return None,
    };
    if path == "-" {
        return None;
    }
    let first = finding.text.split_whitespace().next().unwrap_or("");
    let number = first.trim_start_matches(|c: char| c.is_ascii_uppercase());
    let is_id = number.len() < first.len() && !number.is_empty() && number.chars().all(|c| c.is_ascii_digit());
    let bracketed = first.len() > 2 && first.starts_with('[') && first.ends_with(']');
    let rule = if is_id || bracketed { first } else { &finding.text };
    Some(Key {
        check: check.to_string(),
        path: path.clone(),
        rule: rule.to_string(),
    })
}

/// The keys of the findings in an output, in order, one for each finding that has one.
pub fn keys(check: &str, output: &str) -> Vec<Key> {
    findings(output)
        .iter()
        .filter_map(|finding| key_of(check, finding))
        .collect()
}

fn lint_key(check: &str, finding: &LintFinding) -> Key {
    Key {
        check: check.to_owned(),
        path: finding.path.clone(),
        rule: finding.rule.clone(),
    }
}

/// The known findings: how often each key is recorded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KnownFindings {
    counts: BTreeMap<Key, u32>,
}

impl KnownFindings {
    /// The list recorded from outputs, each given as (check, output).
    pub fn from_outputs<'a>(outputs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut known = Self::default();
        for (check, output) in outputs {
            for key in keys(check, output) {
                known.add(key, 1);
            }
        }
        known
    }

    /// The list read back from its flat form.
    pub fn from_entries(entries: impl IntoIterator<Item = Entry>) -> Self {
        let mut known = Self::default();
        for entry in entries {
            let key = Key {
                check: entry.check,
                path: entry.path,
                rule: entry.rule,
            };
            known.add(key, entry.count);
        }
        known
    }

    /// The list of the linter findings of the check `check`.
    pub fn from_lint(check: &str, found: &[LintFinding]) -> Self {
        let mut known = Self::default();
        for finding in found {
            known.add(lint_key(check, finding), 1);
        }
        known
    }

    pub fn covers(&self, check: &str) -> bool {
        self.counts.keys().any(|key| key.check == check)
    }

    /// The linter findings that the list does not cover, in order.
    pub fn beyond<'a>(&self, check: &str, found: &'a [LintFinding]) -> Vec<&'a LintFinding> {
        let mut left = self.counts.clone();
        let new = found
            .iter()
            .filter(|finding| match left.get_mut(&lint_key(check, finding)) {
                Some(count) if *count > 0 => {
                    *count -= 1;
                    false
                }
                _ => true,
            });
        new.collect()
    }

    /// The flat form of the list, sorted by check, path and rule.
    pub fn entries(&self) -> Vec<Entry> {
        self.counts
            .iter()
            .map(|(key, &count)| Entry {
                check: key.check.clone(),
                path: key.path.clone(),
                rule: key.rule.clone(),
                count,
            })
            .collect()
    }

    /// The findings of an output that the list does not cover.
    pub fn new_in(&self, check: &str, output: &str) -> Judgement {
        let found = findings(output);
        if found.is_empty() {
            return Judgement::NotJudgeable;
        }
        let mut left = self.counts.clone();
        let new = found.into_iter().filter(|finding| {
            let known = key_of(check, finding).and_then(|key| left.get_mut(&key));
            match known {
                Some(count) if *count > 0 => {
                    *count -= 1;
                    false
                }
                _ => true,
            }
        });
        Judgement::New(new.collect())
    }

    fn add(&mut self, key: Key, count: u32) {
        if count == 0 {
            return;
        }
        let known = self.counts.entry(key).or_insert(0);
        *known = known.saturating_add(count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "finding: a.py:3 | B101 assert used\n";

    fn known() -> KnownFindings {
        KnownFindings::from_outputs([("lint", OLD)])
    }

    #[test]
    fn moved_line_numbers_stay_known() {
        let output = "finding: a.py:40 | B101 other words\n";
        let read_back = KnownFindings::from_entries(known().entries());
        assert_eq!(read_back.new_in("lint", output), Judgement::New(Vec::new()));
    }

    #[test]
    fn second_hit_of_a_rule_in_a_file_is_new() {
        let output = format!("{OLD}finding: a.py:9 | B101 again\n");
        let second = findings(&output).split_off(1);
        assert_eq!(known().new_in("lint", &output), Judgement::New(second));
    }

    #[test]
    fn another_check_is_new() {
        let expected = Judgement::New(findings(OLD));
        assert_eq!(known().new_in("types", OLD), expected);
    }

    #[test]
    fn output_without_a_finding_line_is_not_judgeable() {
        let judged = known().new_in("lint", "error: crashed\n");
        assert_eq!(judged, Judgement::NotJudgeable);
    }

    #[test]
    fn a_finding_without_a_key_is_new() {
        let output = "finding: B101 assert used\nfinding: - | B101 assert used\n";
        let known = KnownFindings::from_outputs([("lint", output)]);
        assert_eq!(known, KnownFindings::default());
        assert_eq!(known.new_in("lint", output), Judgement::New(findings(output)));
    }

    #[test]
    fn a_first_word_that_is_no_rule_id_makes_the_text_the_rule() {
        for text in [
            "unused import os",
            "B assert used",
            "101 assert used",
            "B1x assert used",
        ] {
            let output = format!("finding: a.py:3 | {text}\n");
            let rules: Vec<String> = keys("lint", &output).into_iter().map(|k| k.rule).collect();
            assert_eq!(rules, [text]);
        }
    }

    #[test]
    fn a_first_word_in_square_brackets_is_the_rule() {
        let output = "finding: a.ts:4 | [@scope/no-any] Unexpected any\nfinding: a.ts:5 | [] empty\n";
        let rules: Vec<String> = keys("lint", output).into_iter().map(|k| k.rule).collect();
        assert_eq!(rules, ["[@scope/no-any]", "[] empty"]);
    }

    #[test]
    fn the_flat_list_survives_a_serde_round_trip() -> Result<(), serde_json::Error> {
        let text = serde_json::to_string(&known().entries())?;
        let entries: Vec<Entry> = serde_json::from_str(&text)?;
        assert_eq!(KnownFindings::from_entries(entries), known());
        Ok(())
    }

    #[test]
    fn an_entry_of_count_zero_is_not_kept() {
        let mut entries = known().entries();
        entries.iter_mut().for_each(|entry| entry.count = 0);
        assert_eq!(KnownFindings::from_entries(entries), KnownFindings::default());
    }
}
