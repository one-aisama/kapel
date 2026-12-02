//! A busy run limiter is a wait in the list, not no result (R-072, R-064).

use kapel_runs::local::GateRun;
use kapel_runs::run::RunId;
use kapel_runs::slotwait::{DueAction, SlotAnswer, SlotWaits};

/// What is done when a wait for the limiter passes its threshold.
const AT_THRESHOLD: &str = "retry the gate";

/// The runs that wait because the limiter was busy.
#[derive(Debug)]
pub struct SlotDesk {
    waits: SlotWaits,
    threshold_secs: u64,
}

impl SlotDesk {
    pub fn new(threshold_secs: u64) -> Self {
        Self {
            waits: SlotWaits::new(),
            threshold_secs,
        }
    }

    /// Records that the limiter was busy for `run`: one entry however often it is asked.
    pub fn busy(&mut self, run: RunId, now: u64) -> SlotAnswer {
        // A busy limiter has no free slot.
        self.waits.request(run, 0, now, self.threshold_secs, AT_THRESHOLD)
    }

    /// Removes the wait of `run`.
    pub fn free(&mut self, run: RunId) {
        self.waits.release(run);
    }

    /// The actions of the waits that passed the threshold, each given once.
    pub fn due(&mut self, now: u64) -> Vec<DueAction> {
        self.waits.poll(now)
    }
}

/// Whether the report says that the limiter was busy; other no results are not waits.
pub fn is_busy(report: &GateRun) -> bool {
    report.limiter_busy
}

#[cfg(test)]
mod tests {
    use kapel_gate::steps::Gate;
    use kapel_model::RunOutcome;

    use super::*;

    #[test]
    fn a_busy_run_has_one_wait_entry_until_it_is_freed() {
        let mut desk = SlotDesk::new(60);
        assert_eq!(desk.busy(RunId(1), 10), SlotAnswer::Waiting);
        assert_eq!(desk.busy(RunId(1), 50), SlotAnswer::Waiting);
        assert_eq!(desk.waits.len(), 1);
        desk.free(RunId(1));
        assert!(desk.waits.is_empty());
    }

    #[test]
    fn past_the_threshold_the_action_is_due_once() {
        let mut desk = SlotDesk::new(60);
        desk.busy(RunId(1), 10);
        assert!(desk.due(70).is_empty());
        let action = AT_THRESHOLD.to_owned();
        assert_eq!(desk.due(71), [DueAction { run: RunId(1), action }]);
        desk.busy(RunId(1), 80);
        assert!(desk.due(500).is_empty());
    }

    #[test]
    fn only_a_busy_report_is_a_wait() {
        let mut report = GateRun {
            gate: Gate::planned(["test"]),
            prepare_output: None,
            crashed: Vec::new(),
            limiter_busy: false,
        };
        assert_eq!(report.gate.outcome(), RunOutcome::NoResult);
        assert!(!is_busy(&report));
        report.limiter_busy = true;
        assert!(is_busy(&report));
    }
}
