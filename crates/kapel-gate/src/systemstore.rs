//! Results per system: a result of one system is never reused for another (R-133).

use crate::mark::{Fingerprint, GateMark};
use crate::required::{RequiredSystems, system_name};
use crate::results::{Recorded, ResultStore, RunDecision};
use crate::systems::{SystemResult, SystemsVerdict, judge};
use kapel_device::card::Os;

/// One result store per system, so the same commit is run once on each.
#[derive(Debug, Default)]
pub struct OsResultStore {
    stores: Vec<(Os, ResultStore)>,
}

impl OsResultStore {
    /// What to do for this input on this system.
    pub fn decide(&self, system: Os, fp: &Fingerprint) -> RunDecision {
        match self.stores.iter().find(|(os, _)| *os == system) {
            Some((_, store)) => store.decide(fp),
            None => RunDecision::Start,
        }
    }

    /// Keep the mark of a run on this system; only results of one system can differ as flaky.
    pub fn record(&mut self, system: Os, mark: GateMark) -> Recorded {
        if let Some((_, store)) = self.stores.iter_mut().find(|(os, _)| *os == system) {
            return store.record(mark);
        }
        let mut store = ResultStore::default();
        let recorded = store.record(mark);
        self.stores.push((system, store));
        recorded
    }

    /// Inputs that gave both green and red on this system.
    pub fn flaky(&self, system: Os) -> &[Fingerprint] {
        match self.stores.iter().find(|(os, _)| *os == system) {
            Some((_, store)) => store.flaky(),
            None => &[],
        }
    }

    /// The stored result of each system for this input.
    pub fn results(&self, fp: &Fingerprint) -> Vec<SystemResult> {
        self.stores
            .iter()
            .filter_map(|&(system, _)| match self.decide(system, fp) {
                RunDecision::Reuse(mark) => Some(SystemResult { system, mark }),
                RunDecision::Start => None,
            })
            .collect()
    }

    /// The gate outcome of this input over the required systems.
    pub fn verdict(&self, fp: &Fingerprint, required: &RequiredSystems) -> SystemsVerdict {
        judge(fp, required, &self.results(fp))
    }

    /// The one mark of this input over the required systems; a failed step names its system.
    pub fn gate_mark(&self, fp: &Fingerprint, required: &RequiredSystems) -> GateMark {
        let results = self.results(fp);
        let verdict = judge(fp, required, &results);
        let failed_steps = verdict
            .red()
            .iter()
            .flat_map(|&os| results.iter().filter(move |r| r.system == os))
            .flat_map(|r| {
                let name = system_name(r.system);
                r.mark.failed_steps().iter().map(move |step| format!("{name}: {step}"))
            })
            .collect();
        GateMark::combined(fp.clone(), verdict.outcome(), failed_steps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::{Gate, StepResult};
    use Os::{Linux, Windows};
    use kapel_model::RunOutcome;

    fn fp() -> Fingerprint {
        Fingerprint::of("abc", "1")
    }

    fn mark(exit: Option<i32>) -> GateMark {
        let steps = vec![StepResult {
            name: "test".into(),
            exit,
        }];
        GateMark::from_gate(&Gate { steps }, fp())
    }

    fn verdict(store: &OsResultStore) -> SystemsVerdict {
        let required = RequiredSystems::new(vec![Linux, Windows]).unwrap();
        store.verdict(&fp(), &required)
    }

    fn gate_mark(runs: &[(Os, Option<i32>)]) -> GateMark {
        let mut store = OsResultStore::default();
        for &(system, exit) in runs {
            store.record(system, mark(exit));
        }
        let required = RequiredSystems::new(vec![Linux, Windows]).unwrap();
        store.gate_mark(&fp(), &required)
    }

    #[test]
    fn gate_mark_of_windows_red_names_windows_and_does_not_pass() {
        let red = gate_mark(&[(Linux, Some(0)), (Windows, Some(1))]);
        assert_eq!(red.outcome(), RunOutcome::Red);
        assert_eq!(red.failed_steps(), ["windows: test"]);
        assert!(!red.lets_pass(&fp()));
    }

    #[test]
    fn gate_mark_of_both_green_passes_this_fingerprint_only() {
        let green = gate_mark(&[(Linux, Some(0)), (Windows, Some(0))]);
        assert_eq!(green.outcome(), RunOutcome::Green);
        assert!(green.lets_pass(&fp()));
        assert!(!green.lets_pass(&Fingerprint::of("abd", "1")));
    }

    #[test]
    fn gate_mark_with_windows_missing_is_no_result_and_does_not_pass() {
        let missing = gate_mark(&[(Linux, Some(0))]);
        assert_eq!(missing.outcome(), RunOutcome::NoResult);
        assert!(missing.failed_steps().is_empty());
        assert!(!missing.lets_pass(&fp()));
    }

    #[test]
    fn gate_mark_of_both_red_lists_both_in_required_order() {
        let red = gate_mark(&[(Windows, Some(1)), (Linux, Some(1))]);
        assert_eq!(red.outcome(), RunOutcome::Red);
        assert_eq!(red.failed_steps(), ["linux: test", "windows: test"]);
    }

    #[test]
    fn windows_green_then_red_is_red_and_unstable_on_windows_only() {
        let mut store = OsResultStore::default();
        assert!(store.flaky(Windows).is_empty());
        store.record(Linux, mark(Some(0)));
        store.record(Windows, mark(Some(0)));
        store.record(Windows, mark(Some(1)));
        let required = RequiredSystems::new(vec![Linux, Windows]).unwrap();
        let red = store.gate_mark(&fp(), &required);
        assert_eq!(red.outcome(), RunOutcome::Red);
        assert_eq!(red.failed_steps(), ["windows: test"]);
        assert!(!red.lets_pass(&fp()));
        assert_eq!(store.flaky(Windows), [fp()]);
        assert!(store.flaky(Linux).is_empty());
    }

    #[test]
    fn a_red_then_a_run_without_result_is_no_result_with_no_failed_step_on_that_system_only() {
        let mut store = OsResultStore::default();
        store.record(Windows, mark(Some(0)));
        store.record(Linux, mark(Some(1)));
        store.record(Linux, mark(None));
        let required = RequiredSystems::new(vec![Linux, Windows]).unwrap();
        let gate = store.gate_mark(&fp(), &required);
        assert_eq!(gate.outcome(), RunOutcome::NoResult);
        assert!(gate.failed_steps().is_empty());
        assert_eq!(store.decide(Linux, &fp()), RunDecision::Start);
        assert_eq!(store.decide(Windows, &fp()), RunDecision::Reuse(mark(Some(0))));
    }

    #[test]
    fn a_red_then_a_green_is_green() {
        let mut store = OsResultStore::default();
        store.record(Windows, mark(Some(0)));
        store.record(Linux, mark(Some(1)));
        store.record(Linux, mark(Some(0)));
        assert_eq!(verdict(&store).outcome(), RunOutcome::Green);
        assert_eq!(store.decide(Windows, &fp()), RunDecision::Reuse(mark(Some(0))));
    }

    #[test]
    fn different_outcomes_on_two_systems_are_not_unstable() {
        let mut store = OsResultStore::default();
        store.record(Linux, mark(Some(0)));
        store.record(Windows, mark(Some(1)));
        assert!(store.flaky(Linux).is_empty());
        assert!(store.flaky(Windows).is_empty());
    }

    #[test]
    fn linux_green_is_reused_for_linux_only() {
        let mut store = OsResultStore::default();
        assert_eq!(store.record(Linux, mark(Some(0))), Recorded::Stored);
        assert_eq!(store.decide(Windows, &fp()), RunDecision::Start);
        assert_eq!(store.decide(Linux, &fp()), RunDecision::Reuse(mark(Some(0))));
    }

    #[test]
    fn linux_green_then_windows_red_is_stored_twice_and_red() {
        let mut store = OsResultStore::default();
        assert_eq!(store.record(Linux, mark(Some(0))), Recorded::Stored);
        assert_eq!(store.record(Windows, mark(Some(1))), Recorded::Stored);
        assert_eq!(verdict(&store).outcome(), RunOutcome::Red);
        assert_eq!(verdict(&store).red(), [Windows]);
    }

    #[test]
    fn both_green_is_green() {
        let mut store = OsResultStore::default();
        store.record(Linux, mark(Some(0)));
        store.record(Windows, mark(Some(0)));
        assert_eq!(verdict(&store).outcome(), RunOutcome::Green);
    }

    #[test]
    fn windows_no_result_is_not_stored_and_verdict_is_no_result() {
        let mut store = OsResultStore::default();
        store.record(Linux, mark(Some(0)));
        assert_eq!(store.record(Windows, mark(None)), Recorded::Ignored);
        assert_eq!(store.decide(Windows, &fp()), RunDecision::Start);
        let linux = SystemResult {
            system: Linux,
            mark: mark(Some(0)),
        };
        assert_eq!(store.results(&fp()), [linux]);
        assert_eq!(verdict(&store).outcome(), RunOutcome::NoResult);
    }
}
