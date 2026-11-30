//! Rule violations per rule and the rules loaded per session, from rule_violated and rules_loaded events (R-105).

use crate::datafield::text_field;
use crate::kind::RULE_VIOLATED;
use std::collections::{BTreeMap, BTreeSet};

/// One rules_loaded event: the session and the rule names it loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesLoaded {
    pub session: String,
    pub rules: Vec<String>,
}

/// `data.rule` of each rule_violated event, in journal order; an event without a usable name is skipped.
pub fn violated_rules(events: &[kapel_journal::Recorded]) -> Vec<String> {
    events
        .iter()
        .filter(|e| e.event().kind == RULE_VIOLATED)
        .filter_map(|e| text_field(e, "rule"))
        .map(str::to_string)
        .collect()
}

/// Violations per rule name; an empty name counts as "unknown". No events give an empty map.
pub fn rule_violations(rules: &[String]) -> BTreeMap<String, u64> {
    let mut counts = BTreeMap::new();
    for rule in rules {
        let name = if rule.is_empty() { "unknown" } else { rule };
        *counts.entry(name.to_string()).or_insert(0) += 1;
    }
    counts
}

/// All violations together.
pub fn total_violations(rules: &[String]) -> u64 {
    rules.len() as u64
}

/// Per session the union of the rules of all its rules_loaded events.
pub fn loaded_rules(events: &[RulesLoaded]) -> BTreeMap<String, BTreeSet<String>> {
    let mut loaded: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for event in events {
        loaded
            .entry(event.session.clone())
            .or_default()
            .extend(event.rules.iter().cloned());
    }
    loaded
}

/// Rules of the list that no session loaded, sorted.
pub fn never_loaded(all_rules: &[String], events: &[RulesLoaded]) -> Vec<String> {
    let seen: BTreeSet<&String> = events.iter().flat_map(|e| e.rules.iter()).collect();
    let mut missing: Vec<String> = all_rules.iter().filter(|r| !seen.contains(r)).cloned().collect();
    missing.sort();
    missing.dedup();
    missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testjournal::appended;
    use serde_json::json;

    fn violated(name: &str, given: &[(&str, serde_json::Value)]) -> Vec<String> {
        let envelopes = given
            .iter()
            .map(|(kind, data)| json!({"kind": kind, "project": "p", "who": {"role": "program"}, "data": data}));
        violated_rules(&appended(name, envelopes.collect()))
    }

    #[test]
    fn violated_rules_reads_names_in_journal_order() {
        let found = violated(
            "rules-names",
            &[
                (RULE_VIOLATED, json!({"rule": "b"})),
                ("rules_loaded", json!({"rule": "other-kind"})),
                (RULE_VIOLATED, json!({"rule": "a"})),
                (RULE_VIOLATED, json!({"rule": "b"})),
            ],
        );
        assert_eq!(found, names(&["b", "a", "b"]));
    }

    #[test]
    fn violated_rules_skips_missing_or_malformed_names() {
        let found = violated(
            "rules-malformed",
            &[
                (RULE_VIOLATED, serde_json::Value::Null),
                (RULE_VIOLATED, json!({})),
                (RULE_VIOLATED, json!({"rule": 7})),
                (RULE_VIOLATED, json!({"rule": "  "})),
                (RULE_VIOLATED, json!({"rule": "a"})),
            ],
        );
        assert_eq!(found, names(&["a"]));
    }

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn load(session: &str, rules: &[&str]) -> RulesLoaded {
        RulesLoaded {
            session: session.to_string(),
            rules: names(rules),
        }
    }

    #[test]
    fn counts_per_rule_and_total() {
        let events = names(&["a", "b", "a"]);
        let counts = rule_violations(&events);
        assert_eq!(counts.get("a"), Some(&2));
        assert_eq!(counts.get("b"), Some(&1));
        assert_eq!(total_violations(&events), 3);
    }

    #[test]
    fn empty_name_goes_to_unknown() {
        let counts = rule_violations(&names(&["", "a"]));
        assert_eq!(counts.get("unknown"), Some(&1));
        assert_eq!(counts.len(), 2);
    }

    #[test]
    fn two_loads_of_one_session_unite() {
        let loaded = loaded_rules(&[load("s1", &["a", "b"]), load("s1", &["b", "c"]), load("s2", &["a"])]);
        assert_eq!(loaded["s1"], names(&["a", "b", "c"]).into_iter().collect());
        assert_eq!(loaded["s2"], names(&["a"]).into_iter().collect());
    }

    #[test]
    fn rule_loaded_by_no_session_is_listed() {
        let missing = never_loaded(&names(&["z", "a", "b"]), &[load("s1", &["b"])]);
        assert_eq!(missing, names(&["a", "z"]));
    }

    #[test]
    fn empty_inputs_give_empty_results() {
        assert!(rule_violations(&[]).is_empty());
        assert_eq!(total_violations(&[]), 0);
        assert!(loaded_rules(&[]).is_empty());
        assert!(never_loaded(&[], &[]).is_empty());
    }
}
