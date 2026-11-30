//! Detect weakening of tests against recorded signs: deleted, skipped, fewer checks, lower threshold (R-054).

use std::collections::{BTreeMap, BTreeSet};

/// Recorded signs of a test set: checks, thresholds and skipped tests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TestSigns {
    pub checks: BTreeMap<String, u32>,
    pub thresholds: BTreeMap<String, u64>,
    pub skipped: BTreeSet<String>,
}

/// One way a test was weakened.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Weakening {
    Deleted(String),
    Skipped(String),
    FewerChecks { test: String, from: u32, to: u32 },
    LowerThreshold { test: String, from: u64, to: u64 },
}

impl Weakening {
    fn test(&self) -> &str {
        match self {
            Weakening::Deleted(t) | Weakening::Skipped(t) => t,
            Weakening::FewerChecks { test, .. } | Weakening::LowerThreshold { test, .. } => test,
        }
    }
}

/// Compare old and new signs and list every weakening, sorted by test name then kind.
pub fn detect_weakening(old: &TestSigns, new: &TestSigns) -> Vec<Weakening> {
    let mut out = Vec::new();
    for (test, &from) in &old.checks {
        match new.checks.get(test) {
            None => out.push(Weakening::Deleted(test.clone())),
            Some(&to) if to < from => out.push(Weakening::FewerChecks {
                test: test.clone(),
                from,
                to,
            }),
            Some(_) => {}
        }
    }
    for (test, &from) in &old.thresholds {
        if let Some(&to) = new.thresholds.get(test) {
            if to < from {
                out.push(Weakening::LowerThreshold {
                    test: test.clone(),
                    from,
                    to,
                });
            }
        }
    }
    for test in new.skipped.difference(&old.skipped) {
        out.push(Weakening::Skipped(test.clone()));
    }
    out.sort_by(|a, b| a.test().cmp(b.test()).then_with(|| a.cmp(b)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signs(checks: &[(&str, u32)], thr: &[(&str, u64)], skipped: &[&str]) -> TestSigns {
        TestSigns {
            checks: checks.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            thresholds: thr.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            skipped: skipped.iter().map(|k| k.to_string()).collect(),
        }
    }

    #[test]
    fn deleted_and_lower_threshold_reported() {
        let old = signs(&[("a", 2), ("b", 3)], &[("b", 90)], &[]);
        let new = signs(&[("b", 3)], &[("b", 80)], &[]);
        assert_eq!(
            detect_weakening(&old, &new),
            vec![
                Weakening::Deleted("a".into()),
                Weakening::LowerThreshold {
                    test: "b".into(),
                    from: 90,
                    to: 80
                },
            ]
        );
    }

    #[test]
    fn unchanged_is_empty() {
        let s = signs(&[("a", 2)], &[("a", 5)], &["z"]);
        assert!(detect_weakening(&s, &s).is_empty());
    }

    #[test]
    fn additions_and_raises_are_not_reported() {
        let old = signs(&[("a", 2)], &[("a", 5)], &[]);
        let new = signs(&[("a", 4), ("c", 1)], &[("a", 9)], &[]);
        assert!(detect_weakening(&old, &new).is_empty());
    }

    #[test]
    fn skipping_and_fewer_checks_reported() {
        let old = signs(&[("a", 4), ("b", 1)], &[], &[]);
        let new = signs(&[("a", 1), ("b", 1)], &[], &["b"]);
        assert_eq!(
            detect_weakening(&old, &new),
            vec![
                Weakening::FewerChecks {
                    test: "a".into(),
                    from: 4,
                    to: 1
                },
                Weakening::Skipped("b".into()),
            ]
        );
    }
}
