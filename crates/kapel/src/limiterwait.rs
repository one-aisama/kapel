//! A busy run limiter is a wait in the list, not no result (R-072, R-064).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kapel_runs::local::GateRun;
use kapel_runs::run::RunId;
use kapel_runs::slotwait::{DueAction, SlotAnswer, SlotWaits};

/// What is done when a wait for the limiter passes its threshold.
const AT_THRESHOLD: &str = "retry the gate";

/// The first pause of a run that waits for the limiter, in seconds; each later one is twice as long.
pub(crate) const FIRST_WAIT_SECS: u64 = 5;
/// No wait of a run for the limiter is longer than this, in seconds.
const LONGEST_WAIT_SECS: u64 = 60;

/// The pause after the first busy answer of the limiter; each later one is twice as long.
pub(crate) const FIRST_PAUSE: Duration = Duration::from_secs(1);
/// No pause between two runs of a busy gate is longer than this.
pub(crate) const LONGEST_PAUSE: Duration = Duration::from_secs(30);
/// A gate whose limiter is still busy after this long is given up as no result.
pub(crate) const GIVE_UP: Duration = Duration::from_secs(60 * 60);

/// The runs that wait because the limiter was busy.
#[derive(Debug)]
pub struct SlotDesk {
    waits: SlotWaits,
    pub(crate) threshold_secs: u64,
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
        let answer = self.waits.request(run, 0, now, self.threshold_secs, AT_THRESHOLD);
        // The next wait is twice as long.
        self.threshold_secs = (self.threshold_secs * 2).min(LONGEST_WAIT_SECS);
        answer
    }

    /// Records the wait of `run` as due at once, for a run that another device can take; the threshold stays.
    pub fn busy_at_once(&mut self, run: RunId, now: u64) -> SlotAnswer {
        // The wait passes its threshold only after a full second.
        self.waits.request(run, 0, now.saturating_sub(1), 0, AT_THRESHOLD)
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

/// Runs the gate again while the limiter is busy, pausing in the program in between: a busy
/// limiter is a wait, not a result (R-072, R-064). The first busy answer sets `waited`. After
/// [`GIVE_UP`] the busy report is returned.
pub(crate) fn wait_while_busy(
    mut run: impl FnMut() -> GateRun,
    mut sleep: impl FnMut(Duration),
    waited: &AtomicBool,
) -> GateRun {
    let mut report = run();
    let since = Instant::now();
    let (mut pause, mut slept) = (FIRST_PAUSE, Duration::ZERO);
    // The runs count towards the limit too: a limiter may take long to answer that it is busy.
    while is_busy(&report) && since.elapsed().max(slept) < GIVE_UP {
        waited.store(true, Ordering::Release);
        sleep(pause);
        slept += pause;
        pause = (pause * 2).min(LONGEST_PAUSE);
        report = run();
    }
    report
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
            unstarted: Vec::new(),
            missing_tools: Vec::new(),
            missing_steps: Vec::new(),
        };
        assert_eq!(report.gate.outcome(), RunOutcome::NoResult);
        assert!(!is_busy(&report));
        report.limiter_busy = true;
        assert!(is_busy(&report));
    }
}
