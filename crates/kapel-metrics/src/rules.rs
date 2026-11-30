//! Rule violations per rule, loaded rules per session: from rule_violated, rules_loaded and session_started (R-105).

use crate::datafield::{no_data, text_field};
use crate::kind::{RULE_VIOLATED, RULES_LOADED, SESSION_STARTED};
use std::collections::{BTreeMap, BTreeSet};

/// The session and the rule names of one rules_loaded event, or of a session that started without a usable one;
/// `None` means the harness did not give them ('no data').
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesLoaded {
    pub session: String,
    pub rules: Option<Vec<String>>,
}

/// What is known about the rules one session loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadedRules {
    Rules(BTreeSet<String>),
    NoData,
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

/// One entry per usable rules_loaded event, in journal order. An event without a session, with a malformed `no_data`,
/// or without a usable `rules` list that `no_data` does not excuse is skipped.
/// After these comes one entry with no rules for each session that has a session_started event and no usable
/// rules_loaded event, in the journal order of its first session_started; a session_started without a session is skipped.
pub fn rules_loaded(events: &[kapel_journal::Recorded]) -> Vec<RulesLoaded> {
    let mut loaded: Vec<RulesLoaded> = events
        .iter()
        .filter(|e| e.event().kind == RULES_LOADED)
        .filter_map(loaded_event)
        .collect();
    let mut seen: BTreeSet<String> = loaded.iter().map(|entry| entry.session.clone()).collect();
    for event in events.iter().filter(|e| e.event().kind == SESSION_STARTED) {
        if let Some(session) = session_of(event)
            && seen.insert(session.clone())
        {
            loaded.push(RulesLoaded {
                session: session.clone(),
                rules: None,
            });
        }
    }
    loaded
}

fn session_of(event: &kapel_journal::Recorded) -> Option<&String> {
    event.event().who.session.as_ref().filter(|s| !s.trim().is_empty())
}

fn loaded_event(event: &kapel_journal::Recorded) -> Option<RulesLoaded> {
    let session = session_of(event)?;
    let rules = if no_data(event, "rules")? {
        None
    } else {
        let list = event.event().data.as_ref()?.get("rules")?.as_array()?;
        let name = |v: &serde_json::Value| v.as_str().filter(|s| !s.trim().is_empty()).map(str::to_string);
        Some(list.iter().map(name).collect::<Option<Vec<_>>>()?)
    };
    Some(RulesLoaded {
        session: session.clone(),
        rules,
    })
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

/// Per session the union of the rules of all its rules_loaded events; `NoData` if any of them has none, as a union with an unknown part must not look complete.
pub fn loaded_rules(events: &[RulesLoaded]) -> BTreeMap<String, LoadedRules> {
    let mut loaded = BTreeMap::new();
    for event in events {
        let entry = loaded
            .entry(event.session.clone())
            .or_insert_with(|| LoadedRules::Rules(BTreeSet::new()));
        match (&mut *entry, &event.rules) {
            (LoadedRules::Rules(union), Some(rules)) => union.extend(rules.iter().cloned()),
            _ => *entry = LoadedRules::NoData,
        }
    }
    loaded
}

/// Rules of the list that no session loaded, sorted; `None` if any event has no data, as then no rule is known to be never loaded.
pub fn never_loaded(all_rules: &[String], events: &[RulesLoaded]) -> Option<Vec<String>> {
    let mut seen = BTreeSet::new();
    for event in events {
        seen.extend(event.rules.as_ref()?);
    }
    let mut missing: Vec<String> = all_rules.iter().filter(|r| !seen.contains(r)).cloned().collect();
    missing.sort();
    missing.dedup();
    Some(missing)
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

    fn read_loads(name: &str, given: &[(Option<&str>, serde_json::Value)]) -> Vec<RulesLoaded> {
        let envelopes = given.iter().map(|(session, data)| {
            let who = json!({"role": "program", "session": session});
            json!({"kind": RULES_LOADED, "project": "p", "who": who, "data": data})
        });
        rules_loaded(&appended(name, envelopes.collect()))
    }

    #[test]
    fn rules_loaded_reads_lists_and_no_data_in_journal_order() {
        let found = read_loads(
            "rules-loaded",
            &[
                (Some("s2"), json!({"rules": ["b", "a"]})),
                (Some("s1"), json!({"rules": [], "no_data": []})),
                (Some("s3"), json!({"no_data": ["rules"]})),
                (Some("s4"), json!({"rules": ["a"], "no_data": ["other", "rules"]})),
                (Some("s5"), json!({"rules": 7, "no_data": ["rules"]})),
                (Some("s6"), json!({"rules": ["a"], "no_data": ["other"]})),
            ],
        );
        let expected = [
            load("s2", &["b", "a"]),
            load("s1", &[]),
            no_data("s3"),
            no_data("s4"),
            no_data("s5"),
            load("s6", &["a"]),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn rules_loaded_skips_missing_or_malformed_fields() {
        let found = read_loads(
            "rules-loaded-malformed",
            &[
                (None, json!({"rules": ["a"]})),
                (Some("  "), json!({"rules": ["a"]})),
                (Some("s"), serde_json::Value::Null),
                (Some("s"), json!({})),
                (Some("s"), json!({"rules": "a"})),
                (Some("s"), json!({"rules": ["a", 7]})),
                (Some("s"), json!({"rules": ["a", "  "]})),
                (Some("s"), json!({"rules": ["a"], "no_data": "rules"})),
                (Some("s"), json!({"rules": ["a"], "no_data": null})),
                (Some("s"), json!({"no_data": ["rules", 7]})),
                (Some("s"), json!({"no_data": ["other"]})),
            ],
        );
        assert_eq!(found, []);
    }

    #[test]
    fn rules_loaded_ignores_other_kinds() {
        let envelope = json!({"kind": RULE_VIOLATED, "project": "p", "who": {"role": "program", "session": "s"},
            "data": {"rules": ["a"]}});
        assert!(rules_loaded(&appended("rules-loaded-kinds", vec![envelope])).is_empty());
    }

    fn read_kinds(name: &str, given: &[(&str, Option<&str>)]) -> Vec<RulesLoaded> {
        let envelopes = given.iter().map(|(kind, session)| {
            let who = json!({"role": "program", "session": session});
            json!({"kind": kind, "project": "p", "who": who, "data": {"rules": ["a"]}})
        });
        rules_loaded(&appended(name, envelopes.collect()))
    }

    #[test]
    fn started_session_without_rules_loaded_is_no_data() {
        let found = read_kinds("rules-silent", &[(SESSION_STARTED, Some("s1"))]);
        assert_eq!(loaded_rules(&found)["s1"], LoadedRules::NoData);
        assert_eq!(never_loaded(&names(&["a"]), &found), None);
    }

    #[test]
    fn started_session_with_rules_loaded_gets_no_extra_entry() {
        let given = [(SESSION_STARTED, Some("s1")), (RULES_LOADED, Some("s1"))];
        assert_eq!(read_kinds("rules-started-loaded", &given), [load("s1", &["a"])]);
    }

    #[test]
    fn silent_sessions_get_one_entry_each_after_the_loaded_ones() {
        let given = [
            (SESSION_STARTED, Some("s2")),
            (SESSION_STARTED, None),
            (SESSION_STARTED, Some("  ")),
            (SESSION_STARTED, Some("s1")),
            (SESSION_STARTED, Some("s2")),
            (RULES_LOADED, Some("s3")),
        ];
        let expected = [load("s3", &["a"]), no_data("s2"), no_data("s1")];
        assert_eq!(read_kinds("rules-silent-order", &given), expected);
    }

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn load(session: &str, rules: &[&str]) -> RulesLoaded {
        RulesLoaded {
            session: session.to_string(),
            rules: Some(names(rules)),
        }
    }

    fn no_data(session: &str) -> RulesLoaded {
        RulesLoaded {
            session: session.to_string(),
            rules: None,
        }
    }

    fn known(rules: &[&str]) -> LoadedRules {
        LoadedRules::Rules(names(rules).into_iter().collect())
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
        assert_eq!(loaded["s1"], known(&["a", "b", "c"]));
        assert_eq!(loaded["s2"], known(&["a"]));
    }

    #[test]
    fn only_no_data_gives_no_data() {
        let loaded = loaded_rules(&[no_data("s1")]);
        assert_eq!(loaded["s1"], LoadedRules::NoData);
    }

    #[test]
    fn mixed_session_is_no_data_in_both_orders() {
        for events in [[load("s1", &["a"]), no_data("s1")], [no_data("s1"), load("s1", &["a"])]] {
            assert_eq!(loaded_rules(&events)["s1"], LoadedRules::NoData);
        }
    }

    #[test]
    fn no_data_leaves_other_sessions_unaffected() {
        let loaded = loaded_rules(&[load("s2", &["a"]), no_data("s1"), load("s3", &[])]);
        assert_eq!(loaded["s2"], known(&["a"]));
        assert_eq!(loaded["s3"], known(&[]));
    }

    #[test]
    fn never_loaded_is_unknown_with_any_no_data() {
        let missing = never_loaded(&names(&["a", "b"]), &[load("s1", &["a"]), no_data("s2")]);
        assert_eq!(missing, None);
    }

    #[test]
    fn rule_loaded_by_no_session_is_listed() {
        let missing = never_loaded(&names(&["z", "a", "b"]), &[load("s1", &["b"])]);
        assert_eq!(missing, Some(names(&["a", "z"])));
    }

    #[test]
    fn empty_inputs_give_empty_results() {
        assert!(rule_violations(&[]).is_empty());
        assert_eq!(total_violations(&[]), 0);
        assert!(loaded_rules(&[]).is_empty());
        assert_eq!(never_loaded(&[], &[]), Some(Vec::new()));
    }
}
