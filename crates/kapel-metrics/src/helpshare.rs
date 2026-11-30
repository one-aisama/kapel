//! Did-not-help share of checks: how often a check was marked as not helping (R-089, R-097, R-105).

use crate::MetricValue;
use std::collections::BTreeMap;

/// One check_marked event: the check and whether it helped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckMark {
    pub check: String,
    pub helped: bool,
}

/// Per check: the share of its marks that say it did not help.
pub fn did_not_help_share(marks: &[CheckMark]) -> BTreeMap<String, MetricValue> {
    let mut counts: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for mark in marks {
        let entry = counts.entry(mark.check.as_str()).or_insert((0, 0));
        entry.0 += u64::from(!mark.helped);
        entry.1 += 1;
    }
    counts
        .into_iter()
        .map(|(check, (part, whole))| (check.to_string(), MetricValue::Share { part, whole }))
        .collect()
}

/// The share of all marks that say the check did not help; no marks is `NoData`.
pub fn overall_did_not_help(marks: &[CheckMark]) -> MetricValue {
    if marks.is_empty() {
        return MetricValue::NoData;
    }
    let part = marks.iter().filter(|m| !m.helped).count() as u64;
    MetricValue::Share {
        part,
        whole: marks.len() as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(check: &str, helped: bool) -> CheckMark {
        CheckMark {
            check: check.to_string(),
            helped,
        }
    }

    fn sample() -> Vec<CheckMark> {
        vec![
            mark("lint", true),
            mark("lint", false),
            mark("lint", true),
            mark("lint", true),
            mark("fmt", true),
            mark("fmt", true),
        ]
    }

    #[test]
    fn one_of_four_not_helped_is_a_quarter() {
        let map = did_not_help_share(&sample());
        assert_eq!(map["lint"], MetricValue::Share { part: 1, whole: 4 });
        assert_eq!(map["lint"].ratio(), Some(0.25));
    }

    #[test]
    fn checks_do_not_mix() {
        let map = did_not_help_share(&sample());
        assert_eq!(map.len(), 2);
        assert_eq!(map["fmt"], MetricValue::Share { part: 0, whole: 2 });
    }

    #[test]
    fn overall_counts_all_marks() {
        assert_eq!(
            overall_did_not_help(&sample()),
            MetricValue::Share { part: 1, whole: 6 }
        );
    }

    #[test]
    fn empty_gives_empty_map_and_no_data() {
        assert!(did_not_help_share(&[]).is_empty());
        assert_eq!(overall_did_not_help(&[]), MetricValue::NoData);
    }

    #[test]
    fn all_helped_gives_part_zero() {
        let map = did_not_help_share(&[mark("a", true), mark("a", true)]);
        assert_eq!(map["a"], MetricValue::Share { part: 0, whole: 2 });
    }
}
