//! Results keyed by commit fingerprint: no repeated run, flaky detection (R-055, R-064).

use crate::mark::{Fingerprint, GateMark};
use kapel_model::RunOutcome;
use std::collections::BTreeMap;

/// What to do for a given input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunDecision {
    /// A Green or Red result already exists; do not run again.
    Reuse(GateMark),
    /// No usable result; start a run.
    Start,
}

/// What `record` did with a mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    Stored,
    Same,
    /// Same input, different outcome: the input is unstable and the newer result is kept.
    Flaky {
        first: GateMark,
        second: GateMark,
    },
    /// A NoResult mark is never stored; it removes the result stored for its input.
    Ignored,
}

/// A run in progress for some commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRef {
    pub run_id: String,
    pub commit: String,
}

/// One result per fingerprint: that of its newest run.
#[derive(Debug, Default)]
pub struct ResultStore {
    results: BTreeMap<Fingerprint, GateMark>,
    flaky: Vec<Fingerprint>,
}

impl ResultStore {
    pub fn decide(&self, fp: &Fingerprint) -> RunDecision {
        match self.results.get(fp) {
            Some(mark) => RunDecision::Reuse(mark.clone()),
            None => RunDecision::Start,
        }
    }

    pub fn record(&mut self, mark: GateMark) -> Recorded {
        let fp = mark.fingerprint().clone();
        if mark.outcome() == RunOutcome::NoResult {
            self.results.remove(&fp);
            return Recorded::Ignored;
        }
        match self.results.insert(fp.clone(), mark.clone()) {
            None => Recorded::Stored,
            Some(first) if first.outcome() == mark.outcome() => Recorded::Same,
            Some(first) => {
                if !self.flaky.contains(&fp) {
                    self.flaky.push(fp);
                }
                Recorded::Flaky { first, second: mark }
            }
        }
    }

    /// Fingerprints that produced different outcomes for the same input.
    pub fn flaky(&self) -> &[Fingerprint] {
        &self.flaky
    }

    /// Runs whose commit differs from the new tip: these are stale and must be cancelled.
    pub fn cancel_stale(&mut self, running: &[RunRef], current_tip: &str) -> Vec<RunRef> {
        running.iter().filter(|r| r.commit != current_tip).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::{Gate, StepResult};

    fn mark(fp: &Fingerprint, exit: Option<i32>) -> GateMark {
        let steps = vec![StepResult { name: "s".into(), exit }];
        GateMark::from_gate(&Gate { steps }, fp.clone())
    }

    fn run(id: &str, commit: &str) -> RunRef {
        RunRef {
            run_id: id.into(),
            commit: commit.into(),
        }
    }

    #[test]
    fn second_decide_reuses_and_new_env_starts() {
        let fp = Fingerprint::of("abc", "1");
        let mut store = ResultStore::default();
        assert_eq!(store.decide(&fp), RunDecision::Start);
        let green = mark(&fp, Some(0));
        assert_eq!(store.record(green.clone()), Recorded::Stored);
        assert_eq!(store.decide(&fp), RunDecision::Reuse(green));
        assert_eq!(store.decide(&Fingerprint::of("abc", "2")), RunDecision::Start);
    }

    #[test]
    fn no_result_is_not_cached() {
        let fp = Fingerprint::of("abc", "1");
        let mut store = ResultStore::default();
        assert_eq!(store.record(mark(&fp, None)), Recorded::Ignored);
        assert_eq!(store.decide(&fp), RunDecision::Start);
    }

    #[test]
    fn the_newer_of_two_differing_results_is_reused_and_the_input_is_unstable() {
        let fp = Fingerprint::of("abc", "1");
        let mut store = ResultStore::default();
        let green = mark(&fp, Some(0));
        let red = mark(&fp, Some(1));
        store.record(green.clone());
        assert_eq!(store.record(green.clone()), Recorded::Same);
        assert!(store.flaky().is_empty());
        let got = store.record(red.clone());
        assert_eq!(
            got,
            Recorded::Flaky {
                first: green.clone(),
                second: red.clone()
            }
        );
        assert_eq!(store.flaky(), std::slice::from_ref(&fp));
        assert_eq!(store.decide(&fp), RunDecision::Reuse(red.clone()));
        assert_eq!(store.record(red.clone()), Recorded::Same);
        assert_eq!(
            store.record(green.clone()),
            Recorded::Flaky {
                first: red.clone(),
                second: green.clone()
            }
        );
        assert_eq!(store.flaky(), std::slice::from_ref(&fp));
        assert_eq!(store.decide(&fp), RunDecision::Reuse(green));
    }

    #[test]
    fn red_then_green_is_green_and_unstable() {
        let fp = Fingerprint::of("abc", "1");
        let mut store = ResultStore::default();
        let green = mark(&fp, Some(0));
        let red = mark(&fp, Some(1));
        store.record(red.clone());
        assert_eq!(
            store.record(green.clone()),
            Recorded::Flaky {
                first: red,
                second: green.clone()
            }
        );
        assert_eq!(store.flaky(), std::slice::from_ref(&fp));
        assert_eq!(store.decide(&fp), RunDecision::Reuse(green));
    }

    #[test]
    fn a_newer_no_result_removes_the_stored_result() {
        let fp = Fingerprint::of("abc", "1");
        let mut store = ResultStore::default();
        store.record(mark(&fp, Some(1)));
        assert_eq!(store.record(mark(&fp, None)), Recorded::Ignored);
        assert_eq!(store.decide(&fp), RunDecision::Start);
    }

    #[test]
    fn cancel_stale_returns_only_old_tip_runs() {
        let mut store = ResultStore::default();
        let running = [run("r1", "old"), run("r2", "new"), run("r3", "old")];
        assert_eq!(
            store.cancel_stale(&running, "new"),
            vec![run("r1", "old"), run("r3", "old")]
        );
        assert!(store.cancel_stale(&[], "new").is_empty());
    }
}
