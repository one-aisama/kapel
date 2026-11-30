//! Permanent context size of agents: mean per role and the largest over all roles (R-105).

use crate::MetricValue;
use crate::datafield::no_data;
use crate::kind::SESSION_STARTED;
use kapel_model::Role;
use std::collections::BTreeMap;

/// The size in characters of the permanent context a session reported when it started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextSize {
    pub role: Role,
    /// `None` means the harness could not give the size ('no data').
    pub chars: Option<u64>,
}

/// One entry per usable session_started event, in journal order. An event with a malformed `no_data`, or without an
/// unsigned `context_chars` that `no_data` does not excuse, is skipped.
pub fn context_sizes(events: &[kapel_journal::Recorded]) -> Vec<ContextSize> {
    events
        .iter()
        .filter(|e| e.event().kind == SESSION_STARTED)
        .filter_map(size_event)
        .collect()
}

fn size_event(event: &kapel_journal::Recorded) -> Option<ContextSize> {
    let chars = if no_data(event, "context_chars")? {
        None
    } else {
        Some(event.event().data.as_ref()?.get("context_chars")?.as_u64()?)
    };
    Some(ContextSize {
        role: event.event().who.role,
        chars,
    })
}

/// Mean of the known context sizes per role, keyed by the machine name of the role; roles without a report are
/// absent, and a role whose reports are all unknown has no data.
pub fn context_size(sizes: &[ContextSize]) -> BTreeMap<String, MetricValue> {
    let mut sums: BTreeMap<&str, (u128, u64)> = BTreeMap::new();
    for s in sizes {
        let slot = sums.entry(s.role.label()).or_default();
        if let Some(chars) = s.chars {
            slot.0 += u128::from(chars);
            slot.1 += 1;
        }
    }
    sums.into_iter()
        .map(|(role, (sum, count))| {
            let mean = if count == 0 {
                MetricValue::NoData
            } else {
                MetricValue::Number(sum as f64 / count as f64)
            };
            (role.to_string(), mean)
        })
        .collect()
}

/// The largest known context size over all roles; no data when none is known.
pub fn largest_context(sizes: &[ContextSize]) -> MetricValue {
    sizes
        .iter()
        .filter_map(|s| s.chars)
        .max()
        .map_or(MetricValue::NoData, |m| MetricValue::Number(m as f64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testjournal::appended;
    use serde_json::json;

    fn read_sizes(name: &str, given: &[(&str, &str, serde_json::Value)]) -> Vec<ContextSize> {
        let envelopes = given
            .iter()
            .map(|(kind, role, data)| json!({"kind": kind, "project": "p", "who": {"role": role}, "data": data}));
        context_sizes(&appended(name, envelopes.collect()))
    }

    #[test]
    fn context_sizes_reads_roles_and_no_data_in_journal_order() {
        let found = read_sizes(
            "context-sizes",
            &[
                (SESSION_STARTED, "reviewer", json!({"context_chars": 500})),
                (SESSION_STARTED, "executor", json!({"no_data": ["context_chars"]})),
                ("rules_loaded", "executor", json!({"context_chars": 9})),
                (
                    SESSION_STARTED,
                    "center",
                    json!({"context_chars": 0, "no_data": ["other"]}),
                ),
                (
                    SESSION_STARTED,
                    "executor",
                    json!({"context_chars": "x", "no_data": ["context_chars"]}),
                ),
            ],
        );
        let expected = [
            size(Role::Reviewer, 500),
            unknown(Role::Executor),
            size(Role::Center, 0),
            unknown(Role::Executor),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn context_sizes_skips_missing_or_malformed_fields() {
        let datas = [
            serde_json::Value::Null,
            json!({}),
            json!({"context_chars": "500"}),
            json!({"context_chars": -1}),
            json!({"context_chars": 1.5}),
            json!({"context_chars": null}),
            json!({"no_data": ["other"]}),
            json!({"context_chars": 5, "no_data": "context_chars"}),
            json!({"context_chars": 5, "no_data": null}),
            json!({"no_data": ["context_chars", 7]}),
        ];
        let given = datas.map(|data| (SESSION_STARTED, "executor", data));
        assert_eq!(read_sizes("context-sizes-malformed", &given), []);
    }

    fn size(role: Role, chars: u64) -> ContextSize {
        ContextSize {
            role,
            chars: Some(chars),
        }
    }

    fn unknown(role: Role) -> ContextSize {
        ContextSize { role, chars: None }
    }

    #[test]
    fn mean_of_two_executor_sessions() {
        let map = context_size(&[size(Role::Executor, 1000), size(Role::Executor, 3000)]);
        assert_eq!(map["executor"], MetricValue::Number(2000.0));
    }

    #[test]
    fn mean_of_largest_sizes_does_not_overflow() {
        let map = context_size(&[size(Role::Executor, u64::MAX), size(Role::Executor, u64::MAX)]);
        assert_eq!(map["executor"], MetricValue::Number(u64::MAX as f64));
    }

    #[test]
    fn roles_do_not_mix() {
        let map = context_size(&[size(Role::Executor, 1000), size(Role::Reviewer, 500)]);
        assert_eq!(map.len(), 2);
        assert_eq!(map["executor"], MetricValue::Number(1000.0));
        assert_eq!(map["reviewer"], MetricValue::Number(500.0));
    }

    #[test]
    fn largest_over_all_roles() {
        let sizes = [
            size(Role::Executor, 1000),
            size(Role::Center, 7000),
            size(Role::Reviewer, 500),
        ];
        assert_eq!(largest_context(&sizes), MetricValue::Number(7000.0));
    }

    #[test]
    fn empty_gives_no_data() {
        assert!(context_size(&[]).is_empty());
        assert_eq!(largest_context(&[]), MetricValue::NoData);
    }

    #[test]
    fn all_unknown_role_has_no_data() {
        let map = context_size(&[unknown(Role::Executor), unknown(Role::Executor)]);
        assert_eq!(map.len(), 1);
        assert_eq!(map["executor"], MetricValue::NoData);
    }

    #[test]
    fn unknown_is_not_counted_in_mixed_role() {
        let sizes = [
            size(Role::Executor, 1000),
            unknown(Role::Executor),
            size(Role::Executor, 3000),
        ];
        assert_eq!(context_size(&sizes)["executor"], MetricValue::Number(2000.0));
        assert_eq!(largest_context(&sizes), MetricValue::Number(3000.0));
    }

    #[test]
    fn largest_of_only_unknown_is_no_data() {
        let sizes = [unknown(Role::Executor), unknown(Role::Center)];
        assert_eq!(largest_context(&sizes), MetricValue::NoData);
    }
}
