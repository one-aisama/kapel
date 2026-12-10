//! Unstable tests found by two outcomes on one input, and the quarantine rule (R-150).

use std::collections::{BTreeMap, BTreeSet};

/// Outcomes seen per test and input key: false is fail, true is pass.
#[derive(Debug, Default, Clone)]
pub struct Observed {
    seen: BTreeMap<(String, String), BTreeSet<bool>>,
    last: BTreeMap<String, bool>,
}

impl Observed {
    /// Records an outcome; true when the test now has both outcomes on this input.
    pub fn observe(&mut self, test: &str, input: &str, pass: bool) -> bool {
        self.last.insert(test.to_string(), pass);
        let set = self.seen.entry((test.to_string(), input.to_string())).or_default();
        set.insert(pass);
        set.len() == 2
    }

    /// The latest outcome seen for a test, if any.
    pub fn last(&self, test: &str) -> Option<bool> {
        self.last.get(test).copied()
    }

    /// Sorted names of every test with a recorded outcome.
    pub fn known(&self) -> Vec<String> {
        self.last.keys().cloned().collect()
    }

    /// Folds one compact run: listed tests get their listed outcome, tests that did not run are left out, every other known test repeats its last one.
    pub fn observe_run(&mut self, input: &str, failing: &[String], now_passing: &[String], not_run: &[String]) {
        let carried: Vec<(String, bool)> = self
            .last
            .iter()
            .filter(|(name, _)| ![failing, now_passing, not_run].iter().any(|l| l.contains(name)))
            .map(|(name, pass)| (name.clone(), *pass))
            .collect();
        for (name, pass) in carried {
            self.observe(&name, input, pass);
        }
        for name in failing {
            self.observe(name, input, false);
        }
        for name in now_passing {
            self.observe(name, input, true);
        }
    }

    /// Sorted names of tests with both outcomes on some input.
    pub fn unstable(&self) -> Vec<String> {
        let names: BTreeSet<String> = self
            .seen
            .iter()
            .filter(|(_, outcomes)| outcomes.len() == 2)
            .map(|((test, _), _)| test.clone())
            .collect();
        names.into_iter().collect()
    }
}

/// Why a test cannot leave the gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuarantineError {
    Off,
    NoItem,
    NoTest,
}

impl std::fmt::Display for QuarantineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Off => write!(f, "quarantine is off: no test leaves the gate"),
            Self::NoItem => write!(f, "a test leaves the gate only with a plan item to fix it"),
            Self::NoTest => write!(f, "the test name is blank"),
        }
    }
}

impl std::error::Error for QuarantineError {}

/// Tests out of the gate, each with the plan item that fixes it.
#[derive(Debug, Default, Clone)]
pub struct Quarantine {
    items: BTreeMap<String, String>,
}

impl Quarantine {
    pub fn put(&mut self, test: &str, item: &str, known_items: &[String], on: bool) -> Result<(), QuarantineError> {
        if !on {
            return Err(QuarantineError::Off);
        }
        if test.trim().is_empty() {
            return Err(QuarantineError::NoTest);
        }
        if item.trim().is_empty() || !known_items.iter().any(|k| k == item) {
            return Err(QuarantineError::NoItem);
        }
        self.items.insert(test.to_string(), item.to_string());
        Ok(())
    }

    /// Sorted names of tests out of the gate.
    pub fn out_of_gate(&self) -> Vec<String> {
        self.items.keys().cloned().collect()
    }

    pub fn count(&self) -> usize {
        self.items.len()
    }

    pub fn release(&mut self, test: &str) {
        self.items.remove(test);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Vec<String> {
        vec!["P-001".to_string()]
    }

    #[test]
    fn both_outcomes_on_one_input_is_unstable() {
        let mut o = Observed::default();
        assert!(!o.observe("t", "c1", true));
        assert!(o.observe("t", "c1", false));
        assert_eq!(o.unstable(), vec!["t".to_string()]);
    }

    #[test]
    fn same_outcome_twice_is_not_unstable() {
        let mut o = Observed::default();
        o.observe("t", "c1", true);
        assert!(!o.observe("t", "c1", true));
        assert!(o.unstable().is_empty());
    }

    #[test]
    fn two_outcomes_on_different_inputs_is_not_unstable() {
        let mut o = Observed::default();
        o.observe("t", "c1", true);
        assert!(!o.observe("t", "c2", false));
        assert!(o.unstable().is_empty());
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn failing_then_now_passing_on_one_input_is_unstable() {
        let mut o = Observed::default();
        o.observe_run("c1", &names(&["t"]), &[], &[]);
        o.observe_run("c1", &[], &names(&["t"]), &[]);
        assert_eq!(o.unstable(), names(&["t"]));
    }

    #[test]
    fn carried_pass_then_listed_failure_on_one_input_is_unstable() {
        let mut o = Observed::default();
        o.observe_run("c0", &[], &names(&["t"]), &[]);
        o.observe_run("c1", &[], &[], &[]);
        o.observe_run("c1", &names(&["t"]), &[], &[]);
        assert_eq!(o.unstable(), names(&["t"]));
    }

    #[test]
    fn unlisted_test_on_a_new_input_repeats_its_last_outcome() {
        let mut o = Observed::default();
        o.observe_run("c1", &[], &names(&["t"]), &[]);
        o.observe_run("c2", &[], &[], &[]);
        assert!(o.unstable().is_empty());
        assert_eq!(o.last("t"), Some(true));
        assert_eq!(o.last("other"), None);
    }

    #[test]
    fn last_follows_the_latest_observation() {
        let mut o = Observed::default();
        o.observe("t", "c1", true);
        o.observe("t", "c2", false);
        assert_eq!(o.last("t"), Some(false));
    }

    #[test]
    fn put_is_refused_without_a_valid_item_or_with_quarantine_off() {
        let mut q = Quarantine::default();
        assert_eq!(q.put("t", " ", &known(), true), Err(QuarantineError::NoItem));
        assert_eq!(q.put("t", "P-9", &known(), true), Err(QuarantineError::NoItem));
        assert_eq!(q.put("t", "P-001", &known(), false), Err(QuarantineError::Off));
        assert_eq!(q.put(" ", "P-001", &known(), true), Err(QuarantineError::NoTest));
        assert_eq!(q.count(), 0);
    }

    #[test]
    fn count_follows_put_and_release() {
        let mut q = Quarantine::default();
        assert_eq!(q.put("b", "P-001", &known(), true), Ok(()));
        assert_eq!(q.put("a", "P-001", &known(), true), Ok(()));
        assert_eq!(q.count(), 2);
        assert_eq!(q.out_of_gate(), vec!["a".to_string(), "b".to_string()]);
        q.release("a");
        assert_eq!(q.count(), 1);
    }
}
