//! Unit failure counter across all gates: the cut finer decision (R-048, R-059).

use kapel_model::RunOutcome;

/// Counter limits; the values come from settings (R-106), defaults live only here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CounterSettings {
    pub threshold: u32,
    pub cuts_before_stuck: u32,
    /// Failed attempts after a cut with an unchanged failed step set.
    pub no_movement_threshold: u32,
}

impl Default for CounterSettings {
    fn default() -> Self {
        Self {
            threshold: 3,
            cuts_before_stuck: 2,
            no_movement_threshold: 3,
        }
    }
}

/// Why the unit is stuck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StuckReason {
    TwoCutsFailed,
    NoMovement,
}

/// What the center must do after a recorded run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CounterAction {
    Continue,
    CutFiner,
    /// Produced by the stuck decision, not by `record` yet.
    Stuck {
        reason: StuckReason,
        analysis_required: bool,
    },
}

/// One counter across all gates of one unit; also fits a review loop.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnitCounter {
    pub failures: u32,
    pub cuts: u32,
    /// Sorted failed step sets of the red attempts since the last cut.
    pub since_cut: Vec<Vec<String>>,
}

impl UnitCounter {
    /// Record one run of any gate and say what happens next.
    pub fn record(
        &mut self,
        settings: &CounterSettings,
        _gate: &str,
        outcome: RunOutcome,
        failed_steps: &[String],
    ) -> CounterAction {
        if outcome != RunOutcome::Red {
            return CounterAction::Continue;
        }
        let mut steps = failed_steps.to_vec();
        steps.sort();
        self.failures += 1;
        self.since_cut.push(steps);
        if self.failures < settings.threshold {
            return CounterAction::Continue;
        }
        self.cuts += 1;
        self.failures = 0;
        self.since_cut.clear();
        CounterAction::CutFiner
    }

    /// Attempts left by this counter, not by any environment limit (R-059).
    pub fn returns_left(&self, settings: &CounterSettings) -> u32 {
        settings.threshold.saturating_sub(self.failures)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RunOutcome::{Green, NoResult, Red};

    fn run(c: &mut UnitCounter, s: &CounterSettings, seq: &[(&str, RunOutcome)]) -> Vec<CounterAction> {
        seq.iter()
            .map(|(g, o)| c.record(s, g, *o, &["x".to_string()]))
            .collect()
    }

    #[test]
    fn three_gates_reach_threshold_and_cut() {
        let (mut c, s) = (UnitCounter::default(), CounterSettings::default());
        let a = run(&mut c, &s, &[("a", Red), ("b", Red), ("c", Red)]);
        assert_eq!(a[2], CounterAction::CutFiner);
        assert_eq!((c.failures, c.cuts), (0, 1));
    }

    #[test]
    fn no_result_never_counts() {
        let (mut c, s) = (UnitCounter::default(), CounterSettings::default());
        let a = run(&mut c, &s, &[("a", NoResult), ("a", NoResult), ("a", NoResult)]);
        assert!(a.iter().all(|x| *x == CounterAction::Continue));
        assert_eq!(c.failures, 0);
    }

    #[test]
    fn green_does_not_reset_and_returns_left_follows() {
        let (mut c, s) = (UnitCounter::default(), CounterSettings::default());
        assert_eq!(c.returns_left(&s), 3);
        run(&mut c, &s, &[("a", Red), ("a", Green)]);
        assert_eq!(c.failures, 1);
        assert_eq!(c.returns_left(&s), 2);
        run(&mut c, &s, &[("b", Red), ("b", Red)]);
        assert_eq!(c.returns_left(&s), 3);
    }

    #[test]
    fn custom_threshold_moves_the_point() {
        let s = CounterSettings {
            threshold: 2,
            ..CounterSettings::default()
        };
        let mut c = UnitCounter::default();
        let a = run(&mut c, &s, &[("g", Red), ("g", Red)]);
        assert_eq!(a[1], CounterAction::CutFiner);
    }
}
