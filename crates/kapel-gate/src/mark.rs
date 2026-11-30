//! Gate mark: the outcome of a gate run stored with the fingerprint of the tip (R-055, R-058).

use crate::steps::Gate;
use kapel_model::RunOutcome;
use serde::{Deserialize, Serialize};

/// Cache key of a run input: the tip commit plus the environment version.
/// It is a cache key only, not a security feature (64-bit FNV-1a, no collision resistance).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Fingerprint(String);

impl Fingerprint {
    /// Fingerprint of both parts; each part is length-prefixed so ("ab","c") differs from ("a","bc").
    pub fn of(commit: &str, env_version: &str) -> Self {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for part in [commit, env_version] {
            let len = (part.len() as u64).to_le_bytes();
            for byte in len.iter().chain(part.as_bytes()) {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        }
        Self(format!("{hash:016x}"))
    }

    /// The fingerprint as 16 hex digits.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The stored result of a gate run for one tip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateMark {
    fingerprint: Fingerprint,
    outcome: RunOutcome,
    failed_steps: Vec<String>,
}

impl GateMark {
    /// Build the mark from a finished gate; the outcome is taken from the gate itself.
    pub fn from_gate(gate: &Gate, fingerprint: Fingerprint) -> Self {
        Self {
            fingerprint,
            outcome: gate.outcome(),
            failed_steps: gate.failed_steps().into_iter().map(String::from).collect(),
        }
    }

    /// A mark combined from other marks; crate-private, so no outside code picks an outcome.
    pub(crate) fn combined(fingerprint: Fingerprint, outcome: RunOutcome, failed_steps: Vec<String>) -> Self {
        Self {
            fingerprint,
            outcome,
            failed_steps,
        }
    }

    /// The fingerprint this mark was made for.
    pub fn fingerprint(&self) -> &Fingerprint {
        &self.fingerprint
    }

    /// The outcome of the run.
    pub fn outcome(&self) -> RunOutcome {
        self.outcome
    }

    /// Names of the failed steps, in order.
    pub fn failed_steps(&self) -> &[String] {
        &self.failed_steps
    }

    /// True only for a green mark made for the current tip; a stale mark lets nothing pass.
    pub fn lets_pass(&self, current: &Fingerprint) -> bool {
        self.outcome == RunOutcome::Green && self.fingerprint == *current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::StepResult;

    fn mark(codes: &[Option<i32>], fp: &Fingerprint) -> GateMark {
        let steps = codes
            .iter()
            .enumerate()
            .map(|(i, e)| StepResult {
                name: format!("s{i}"),
                exit: *e,
            })
            .collect();
        GateMark::from_gate(&Gate { steps }, fp.clone())
    }

    #[test]
    fn same_inputs_same_fingerprint() {
        assert_eq!(Fingerprint::of("abc", "1"), Fingerprint::of("abc", "1"));
        assert_eq!(Fingerprint::of("abc", "1").as_str().len(), 16);
    }

    #[test]
    fn changed_input_changes_fingerprint() {
        let base = Fingerprint::of("abc", "1");
        assert_ne!(base, Fingerprint::of("abd", "1"));
        assert_ne!(base, Fingerprint::of("abc", "2"));
    }

    #[test]
    fn length_prefix_separates_parts() {
        assert_ne!(Fingerprint::of("ab", "c"), Fingerprint::of("a", "bc"));
    }

    #[test]
    fn green_with_current_fingerprint_passes() {
        let fp = Fingerprint::of("abc", "1");
        assert!(mark(&[Some(0)], &fp).lets_pass(&fp));
    }

    #[test]
    fn green_with_stale_fingerprint_does_not_pass() {
        let old = Fingerprint::of("abc", "1");
        let new = Fingerprint::of("abd", "1");
        assert!(!mark(&[Some(0)], &old).lets_pass(&new));
    }

    #[test]
    fn red_and_no_result_never_pass() {
        let fp = Fingerprint::of("abc", "1");
        let red = mark(&[Some(0), Some(1)], &fp);
        assert_eq!(red.failed_steps(), vec!["s1"]);
        assert!(!red.lets_pass(&fp));
        assert!(!mark(&[None], &fp).lets_pass(&fp));
    }

    #[test]
    fn json_round_trip() {
        let fp = Fingerprint::of("abc", "1");
        let m = mark(&[Some(0), Some(1)], &fp);
        let json = serde_json::to_string(&m).unwrap();
        assert_eq!(serde_json::from_str::<GateMark>(&json).unwrap(), m);
    }
}
