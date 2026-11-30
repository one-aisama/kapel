//! Permanent context size of agents: mean per role and the largest over all roles (R-105).

use crate::MetricValue;
use kapel_model::Role;
use std::collections::BTreeMap;

/// The size in characters of the permanent context a session reported when it started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextSize {
    pub role: Role,
    pub chars: u64,
}

/// Mean context size per role, keyed by the machine name of the role; roles without a report are absent.
pub fn context_size(sizes: &[ContextSize]) -> BTreeMap<String, MetricValue> {
    let mut sums: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for s in sizes {
        let slot = sums.entry(s.role.label()).or_default();
        slot.0 += s.chars;
        slot.1 += 1;
    }
    sums.into_iter()
        .map(|(role, (sum, count))| (role.to_string(), MetricValue::Number(sum as f64 / count as f64)))
        .collect()
}

/// The largest context size over all roles; no data when no session reported one.
pub fn largest_context(sizes: &[ContextSize]) -> MetricValue {
    sizes
        .iter()
        .map(|s| s.chars)
        .max()
        .map_or(MetricValue::NoData, |m| MetricValue::Number(m as f64))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(role: Role, chars: u64) -> ContextSize {
        ContextSize { role, chars }
    }

    #[test]
    fn mean_of_two_executor_sessions() {
        let map = context_size(&[size(Role::Executor, 1000), size(Role::Executor, 3000)]);
        assert_eq!(map["executor"], MetricValue::Number(2000.0));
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
}
