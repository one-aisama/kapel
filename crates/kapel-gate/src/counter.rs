//! Unit failure counter across all gates: the cut finer decision (R-048, R-059).

use kapel_model::RunOutcome;

/// Counter limits; the values come from settings (R-106), defaults live only here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CounterSettings {
    pub threshold: u32,
    pub cuts_before_stuck: u32,
    /// Red attempts in a row with an unchanged failed step set that count as no
    /// movement; counted only after at least one cut.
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
    /// The center must analyse before going on.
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
    /// Sticky: once set, `record` returns it until the center calls `resolve`.
    pub stuck: Option<StuckReason>,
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
        let stuck = |reason| CounterAction::Stuck {
            reason,
            analysis_required: true,
        };
        if let Some(reason) = self.stuck {
            return stuck(reason);
        }
        if outcome != RunOutcome::Red {
            return CounterAction::Continue;
        }
        let mut steps = failed_steps.to_vec();
        steps.sort();
        self.failures += 1;
        self.since_cut.push(steps);
        let n = settings.no_movement_threshold as usize;
        let tail = self.since_cut.len().checked_sub(n).map(|i| &self.since_cut[i..]);
        let still = n > 0 && self.cuts >= 1 && tail.is_some_and(|t| !t[0].is_empty() && t.iter().all(|x| *x == t[0]));
        if still {
            self.stuck = Some(StuckReason::NoMovement);
            return stuck(StuckReason::NoMovement);
        }
        if self.failures < settings.threshold {
            return CounterAction::Continue;
        }
        if self.cuts >= settings.cuts_before_stuck {
            self.stuck = Some(StuckReason::TwoCutsFailed);
            return stuck(StuckReason::TwoCutsFailed);
        }
        self.cuts += 1;
        self.failures = 0;
        self.since_cut.clear();
        CounterAction::CutFiner
    }

    /// The center finished its analysis: clear the stuck state and start counting afresh.
    pub fn resolve(&mut self) {
        self.stuck = None;
        self.failures = 0;
        self.since_cut.clear();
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
            .enumerate()
            .map(|(i, (g, o))| c.record(s, g, *o, &[i.to_string()]))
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

    const STUCK_NO_MOVE: CounterAction = CounterAction::Stuck {
        reason: StuckReason::NoMovement,
        analysis_required: true,
    };

    fn red(c: &mut UnitCounter, s: &CounterSettings, steps: &[&str]) -> CounterAction {
        let v: Vec<String> = steps.iter().map(|x| x.to_string()).collect();
        c.record(s, "g", Red, &v)
    }

    #[test]
    fn two_failed_cuts_are_stuck() {
        let (mut c, s) = (UnitCounter::default(), CounterSettings::default());
        for i in 0..6 {
            red(&mut c, &s, &[&i.to_string()]);
        }
        assert_eq!(c.cuts, 2);
        let a = run(&mut c, &s, &[("g", Red), ("g", Red), ("g", Red)]);
        assert_eq!(
            a[2],
            CounterAction::Stuck {
                reason: StuckReason::TwoCutsFailed,
                analysis_required: true
            }
        );
    }

    #[test]
    fn same_failed_steps_mean_no_movement() {
        let (mut c, s) = (UnitCounter::default(), CounterSettings::default());
        c.cuts = 1;
        red(&mut c, &s, &["x", "y"]);
        red(&mut c, &s, &["y", "x"]);
        assert_eq!(red(&mut c, &s, &["x", "y"]), STUCK_NO_MOVE);
    }

    #[test]
    fn same_steps_before_any_cut_give_cut_finer() {
        let (mut c, s) = (UnitCounter::default(), CounterSettings::default());
        red(&mut c, &s, &["x"]);
        red(&mut c, &s, &["x"]);
        assert_eq!(red(&mut c, &s, &["x"]), CounterAction::CutFiner);
        red(&mut c, &s, &["x"]);
        red(&mut c, &s, &["x"]);
        assert_eq!(red(&mut c, &s, &["x"]), STUCK_NO_MOVE);
    }

    #[test]
    fn stuck_is_sticky_until_resolved() {
        let (mut c, s) = (UnitCounter::default(), CounterSettings::default());
        c.cuts = 1;
        for _ in 0..3 {
            red(&mut c, &s, &["x"]);
        }
        assert_eq!(red(&mut c, &s, &["other"]), STUCK_NO_MOVE);
        assert_eq!(c.record(&s, "g", Green, &[]), STUCK_NO_MOVE);
        c.resolve();
        assert_eq!(c.stuck, None);
        assert_eq!(red(&mut c, &s, &["other"]), CounterAction::Continue);
    }

    #[test]
    fn changing_or_empty_failed_steps_are_movement() {
        let s = CounterSettings::default();
        let after_cut = || UnitCounter {
            cuts: 1,
            ..UnitCounter::default()
        };
        let mut c = after_cut();
        assert_eq!(red(&mut c, &s, &["x"]), CounterAction::Continue);
        assert_eq!(red(&mut c, &s, &["x"]), CounterAction::Continue);
        assert_eq!(red(&mut c, &s, &["y"]), CounterAction::CutFiner);
        let mut c = after_cut();
        let a = [red(&mut c, &s, &[]), red(&mut c, &s, &[]), red(&mut c, &s, &[])];
        assert_eq!(a[2], CounterAction::CutFiner);
    }

    #[test]
    fn no_movement_is_checked_before_threshold() {
        let s = CounterSettings {
            threshold: 5,
            no_movement_threshold: 2,
            ..CounterSettings::default()
        };
        let mut c = UnitCounter {
            cuts: 1,
            ..UnitCounter::default()
        };
        red(&mut c, &s, &["x"]);
        assert_eq!(red(&mut c, &s, &["x"]), STUCK_NO_MOVE);
    }

    #[test]
    fn since_cut_holds_sorted_sets_and_clears_on_cut() {
        let (mut c, s) = (UnitCounter::default(), CounterSettings::default());
        red(&mut c, &s, &["b", "a"]);
        red(&mut c, &s, &["c"]);
        assert_eq!(c.since_cut, vec![vec!["a", "b"], vec!["c"]]);
        red(&mut c, &s, &["d"]);
        assert!(c.since_cut.is_empty());
    }

    #[test]
    fn returns_left_never_goes_below_zero() {
        let (mut c, mut s) = (UnitCounter::default(), CounterSettings::default());
        red(&mut c, &s, &["a"]);
        red(&mut c, &s, &["b"]);
        s.threshold = 1;
        assert_eq!(c.returns_left(&s), 0);
    }

    #[test]
    fn two_cuts_stuck_is_sticky_and_resolve_clears_since_cut() {
        let (mut c, s) = (UnitCounter::default(), CounterSettings::default());
        for i in 0..6 {
            red(&mut c, &s, &[&i.to_string()]);
        }
        let stuck = red(&mut c, &s, &["a"]);
        red(&mut c, &s, &["b"]);
        let a = red(&mut c, &s, &["c"]);
        assert_eq!(
            a,
            CounterAction::Stuck {
                reason: StuckReason::TwoCutsFailed,
                analysis_required: true
            }
        );
        assert_eq!(c.record(&s, "g", Green, &[]), a);
        assert_eq!(red(&mut c, &s, &["d"]), a);
        assert_eq!(stuck, CounterAction::Continue);
        c.resolve();
        assert!(c.since_cut.is_empty());
        c.cuts = 1;
        red(&mut c, &s, &["x"]);
        c.resolve();
        assert_eq!(red(&mut c, &s, &["x"]), CounterAction::Continue);
    }

    #[test]
    fn resolve_clears_history_so_same_steps_are_not_stuck() {
        let (mut c, s) = (UnitCounter::default(), CounterSettings::default());
        c.cuts = 1;
        red(&mut c, &s, &["x"]);
        red(&mut c, &s, &["x"]);
        c.resolve();
        assert_eq!(red(&mut c, &s, &["x"]), CounterAction::Continue);
    }
}
