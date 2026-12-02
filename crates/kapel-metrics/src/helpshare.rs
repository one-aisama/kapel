//! Did-not-help share of checks: the center's 'did not help' marks over a check's triggers (R-089, R-097, R-105).

use crate::MetricValue;
use crate::datafield::text_field;
use crate::kind::{CHECK_MARKED, CHECK_TRIGGERED, GUARD_TRIGGER};
use std::collections::{BTreeMap, BTreeSet};

/// Recorded triggers and 'did not help' marks of checks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckCounts {
    /// One check name per trigger.
    pub triggers: Vec<String>,
    /// One check name per mark.
    pub marks: Vec<String>,
}

/// Reads marks and triggers from journal events; an event with a missing or malformed field is skipped.
/// A mark needs `check` and `reason`; a guard trigger counts for a check only when it names one.
pub fn check_counts(events: &[kapel_journal::Recorded]) -> CheckCounts {
    let mut counts = CheckCounts::default();
    for event in events {
        let Some(check) = text_field(event, "check") else {
            continue;
        };
        match event.event().kind.as_str() {
            CHECK_MARKED if text_field(event, "reason").is_some() => counts.marks.push(check.to_string()),
            CHECK_TRIGGERED | GUARD_TRIGGER => counts.triggers.push(check.to_string()),
            _ => {}
        }
    }
    counts
}

/// Per check: its marks over its triggers, as recorded; a check with no triggers is `NoData`.
pub fn did_not_help_share(counts: &CheckCounts) -> BTreeMap<String, MetricValue> {
    let mut per_check: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for check in &counts.marks {
        per_check.entry(check.as_str()).or_default().0 += 1;
    }
    for check in &counts.triggers {
        per_check.entry(check.as_str()).or_default().1 += 1;
    }
    per_check
        .into_iter()
        .map(|(check, (part, whole))| (check.to_string(), share(part, whole)))
        .collect()
}

/// Marks of checks that have triggers over all triggers; no triggers is `NoData`.
pub fn overall_did_not_help(counts: &CheckCounts) -> MetricValue {
    let triggered: BTreeSet<&String> = counts.triggers.iter().collect();
    let part = counts.marks.iter().filter(|m| triggered.contains(m)).count();
    share(part as u64, counts.triggers.len() as u64)
}

fn share(part: u64, whole: u64) -> MetricValue {
    if whole == 0 {
        return MetricValue::NoData;
    }
    MetricValue::Share { part, whole }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testjournal::appended;
    use serde_json::{Value, json};

    fn names(check: &str, times: usize) -> Vec<String> {
        vec![check.to_string(); times]
    }

    fn counted(name: &str, events: &[(&str, Value)]) -> CheckCounts {
        let envelopes = events
            .iter()
            .map(|(kind, data)| json!({"kind": kind, "project": "p", "who": {"role": "program"}, "data": data}));
        check_counts(&appended(name, envelopes.collect()))
    }

    #[test]
    fn journal_events_give_marks_and_triggers() {
        let counts = counted(
            "helpshare-read",
            &[
                (CHECK_MARKED, json!({"check": "lint", "reason": "noise"})),
                (CHECK_TRIGGERED, json!({"check": "fmt"})),
                (GUARD_TRIGGER, json!({"check": "lint"})),
                (GUARD_TRIGGER, json!({})),
                ("run_started", json!({"check": "lint", "reason": "noise"})),
            ],
        );
        assert_eq!(counts.marks, names("lint", 1));
        assert_eq!(counts.triggers, [names("fmt", 1), names("lint", 1)].concat());
    }

    #[test]
    fn missing_or_malformed_fields_skip_the_event() {
        let counts = counted(
            "helpshare-skip",
            &[
                (CHECK_MARKED, json!({"check": "lint"})),
                (CHECK_MARKED, json!({"check": "lint", "reason": "  "})),
                (CHECK_MARKED, json!({"check": "lint", "reason": 7})),
                (CHECK_MARKED, json!({"reason": "noise"})),
                (CHECK_TRIGGERED, json!({"check": ""})),
                (CHECK_TRIGGERED, json!({"check": ["lint"]})),
                (CHECK_TRIGGERED, Value::Null),
                (GUARD_TRIGGER, json!("lint")),
            ],
        );
        assert_eq!(counts, CheckCounts::default());
    }

    #[test]
    fn eleven_marks_in_a_hundred_triggers() {
        let counts = CheckCounts {
            triggers: names("lint", 100),
            marks: names("lint", 11),
        };
        let expected = MetricValue::Share { part: 11, whole: 100 };
        assert_eq!(did_not_help_share(&counts)["lint"], expected);
        assert_eq!(overall_did_not_help(&counts), expected);
    }

    #[test]
    fn checks_do_not_mix() {
        let counts = CheckCounts {
            triggers: [names("lint", 4), names("fmt", 2)].concat(),
            marks: names("lint", 1),
        };
        let map = did_not_help_share(&counts);
        assert_eq!(map.len(), 2);
        assert_eq!(map["lint"], MetricValue::Share { part: 1, whole: 4 });
        assert_eq!(map["fmt"], MetricValue::Share { part: 0, whole: 2 });
    }

    #[test]
    fn marks_without_triggers_are_no_data_and_left_out_of_overall() {
        let counts = CheckCounts {
            triggers: names("lint", 4),
            marks: [names("lint", 1), names("fmt", 3)].concat(),
        };
        assert_eq!(did_not_help_share(&counts)["fmt"], MetricValue::NoData);
        assert_eq!(overall_did_not_help(&counts), MetricValue::Share { part: 1, whole: 4 });
    }

    #[test]
    fn more_marks_than_triggers_is_reported_as_recorded() {
        let counts = CheckCounts {
            triggers: names("lint", 1),
            marks: names("lint", 2),
        };
        let expected = MetricValue::Share { part: 2, whole: 1 };
        assert_eq!(did_not_help_share(&counts)["lint"], expected);
        assert_eq!(overall_did_not_help(&counts), expected);
    }

    #[test]
    fn empty_gives_empty_map_and_no_data() {
        let counts = CheckCounts::default();
        assert!(did_not_help_share(&counts).is_empty());
        assert_eq!(overall_did_not_help(&counts), MetricValue::NoData);
    }
}
