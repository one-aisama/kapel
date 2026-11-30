//! Detects a flaky run by repeating the same input and comparing outcomes (R-064).

use std::collections::HashMap;

use kapel_model::RunOutcome;

/// Code plus environment package version, computed by the caller.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fingerprint(pub String);

/// What the counted outcomes of one fingerprint say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    NotEnough,
    /// All counted outcomes equal (green or red).
    Stable(RunOutcome),
    /// Both green and red were seen for the same input.
    Flaky {
        greens: u32,
        reds: u32,
    },
}

/// Counted outcomes per fingerprint; no result is never stored.
#[derive(Debug, Default)]
pub struct FlakyTracker {
    seen: HashMap<Fingerprint, (u32, u32)>,
}

impl FlakyTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, fp: &Fingerprint, outcome: RunOutcome) {
        let counts = match outcome {
            RunOutcome::NoResult => return,
            _ => self.seen.entry(fp.clone()).or_default(),
        };
        if outcome == RunOutcome::Green {
            counts.0 = counts.0.saturating_add(1);
        } else {
            counts.1 = counts.1.saturating_add(1);
        }
    }

    fn counts(&self, fp: &Fingerprint) -> (u32, u32) {
        self.seen.get(fp).copied().unwrap_or((0, 0))
    }

    pub fn verdict(&self, fp: &Fingerprint, min_runs: u32) -> Verdict {
        let min_runs = min_runs.max(1);
        match self.counts(fp) {
            (greens, reds) if greens > 0 && reds > 0 => Verdict::Flaky { greens, reds },
            (greens, 0) if greens >= min_runs && greens > 0 => Verdict::Stable(RunOutcome::Green),
            (0, reds) if reds >= min_runs && reds > 0 => Verdict::Stable(RunOutcome::Red),
            _ => Verdict::NotEnough,
        }
    }

    /// True while fewer than `min_runs` outcomes are counted: enqueue the same input again.
    pub fn needs_repeat(&self, fp: &Fingerprint, min_runs: u32) -> bool {
        let (greens, reds) = self.counts(fp);
        greens.saturating_add(reds) < min_runs.max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(s: &str) -> Fingerprint {
        Fingerprint(s.to_owned())
    }

    #[test]
    fn green_and_red_on_one_fingerprint_is_flaky_with_counts() {
        let mut t = FlakyTracker::new();
        t.record(&fp("x"), RunOutcome::Green);
        t.record(&fp("x"), RunOutcome::Red);
        t.record(&fp("x"), RunOutcome::Green);
        assert_eq!(t.verdict(&fp("x"), 3), Verdict::Flaky { greens: 2, reds: 1 });
    }

    #[test]
    fn three_greens_with_min_three_is_stable() {
        let mut t = FlakyTracker::new();
        for _ in 0..2 {
            t.record(&fp("x"), RunOutcome::Green);
        }
        assert_eq!(t.verdict(&fp("x"), 3), Verdict::NotEnough);
        t.record(&fp("x"), RunOutcome::Green);
        assert_eq!(t.verdict(&fp("x"), 3), Verdict::Stable(RunOutcome::Green));
    }

    #[test]
    fn zero_min_runs_counts_as_one() {
        let mut t = FlakyTracker::new();
        assert!(t.needs_repeat(&fp("z"), 0));
        t.record(&fp("z"), RunOutcome::Green);
        assert!(!t.needs_repeat(&fp("z"), 0));
        assert_eq!(t.verdict(&fp("z"), 0), Verdict::Stable(RunOutcome::Green));
    }

    #[test]
    fn stable_red_needs_min_runs_too() {
        let mut t = FlakyTracker::new();
        t.record(&fp("x"), RunOutcome::Red);
        assert_eq!(t.verdict(&fp("x"), 2), Verdict::NotEnough);
        t.record(&fp("x"), RunOutcome::Red);
        assert_eq!(t.verdict(&fp("x"), 2), Verdict::Stable(RunOutcome::Red));
    }

    #[test]
    fn no_result_changes_neither_verdict_nor_count() {
        let mut t = FlakyTracker::new();
        t.record(&fp("x"), RunOutcome::Green);
        t.record(&fp("x"), RunOutcome::NoResult);
        t.record(&fp("y"), RunOutcome::NoResult);
        assert_eq!(t.verdict(&fp("x"), 1), Verdict::Stable(RunOutcome::Green));
        assert!(t.needs_repeat(&fp("x"), 2));
        assert!(t.needs_repeat(&fp("y"), 1));
        assert_eq!(t.verdict(&fp("y"), 1), Verdict::NotEnough);
    }

    #[test]
    fn different_fingerprints_do_not_mix() {
        let mut t = FlakyTracker::new();
        t.record(&fp("a"), RunOutcome::Green);
        t.record(&fp("b"), RunOutcome::Red);
        assert_eq!(t.verdict(&fp("a"), 1), Verdict::Stable(RunOutcome::Green));
        assert_eq!(t.verdict(&fp("b"), 1), Verdict::Stable(RunOutcome::Red));
    }

    #[test]
    fn needs_repeat_flips_to_false_at_min_runs() {
        let mut t = FlakyTracker::new();
        assert!(t.needs_repeat(&fp("x"), 2));
        t.record(&fp("x"), RunOutcome::Green);
        assert!(t.needs_repeat(&fp("x"), 2));
        t.record(&fp("x"), RunOutcome::Red);
        assert!(!t.needs_repeat(&fp("x"), 2));
    }
}
