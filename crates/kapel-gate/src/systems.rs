//! One gate outcome of a commit from the results of its runs on each system (R-133).

use crate::mark::{Fingerprint, GateMark};
use crate::required::RequiredSystems;
use kapel_device::card::Os;
use kapel_model::RunOutcome;

/// The mark of one gate run on one system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemResult {
    pub system: Os,
    pub mark: GateMark,
}

/// The gate outcome of one commit over all systems.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemsVerdict {
    outcome: RunOutcome,
    red: Vec<Os>,
    not_checked: Vec<Os>,
}

impl SystemsVerdict {
    /// The one outcome of the commit.
    pub fn outcome(&self) -> RunOutcome {
        self.outcome
    }

    /// Every system that gave red: required ones in list order, then others as they first appear.
    pub fn red(&self) -> &[Os] {
        &self.red
    }

    /// Required systems with neither a green nor a red result, in list order.
    pub fn not_checked(&self) -> &[Os] {
        &self.not_checked
    }
}

/// Judge `commit` by the results made for its fingerprint; any other result is as if absent.
/// Any red system makes red; otherwise every required system must be green.
pub fn judge(commit: &Fingerprint, required: &RequiredSystems, results: &[SystemResult]) -> SystemsVerdict {
    let counted: Vec<&SystemResult> = results.iter().filter(|r| r.mark.fingerprint() == commit).collect();
    let has = |os: Os, outcome: RunOutcome| counted.iter().any(|r| r.system == os && r.mark.outcome() == outcome);
    let mut red = Vec::new();
    let listed = required.systems().iter().copied();
    for os in listed.chain(counted.iter().map(|r| r.system)) {
        if has(os, RunOutcome::Red) && !red.contains(&os) {
            red.push(os);
        }
    }
    let not_checked: Vec<Os> = required
        .systems()
        .iter()
        .copied()
        .filter(|&os| !has(os, RunOutcome::Green) && !has(os, RunOutcome::Red))
        .collect();
    let outcome = if !red.is_empty() {
        RunOutcome::Red
    } else if !not_checked.is_empty() {
        RunOutcome::NoResult
    } else {
        RunOutcome::Green
    };
    SystemsVerdict {
        outcome,
        red,
        not_checked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::{Gate, StepResult};
    use Os::{Linux, Macos, Windows};
    use RunOutcome::{Green, NoResult, Red};

    fn result(system: Os, exit: Option<i32>, commit: &str) -> SystemResult {
        let step = StepResult {
            name: "test".into(),
            exit,
        };
        let gate = Gate { steps: vec![step] };
        let mark = GateMark::from_gate(&gate, Fingerprint::of(commit, "1"));
        SystemResult { system, mark }
    }

    fn check(required: &[Os], results: &[SystemResult], outcome: RunOutcome, red: &[Os], not_checked: &[Os]) {
        let required = RequiredSystems::new(required.to_vec()).unwrap();
        let verdict = judge(&Fingerprint::of("abc", "1"), &required, results);
        assert_eq!(verdict.outcome(), outcome);
        assert_eq!(verdict.red(), red);
        assert_eq!(verdict.not_checked(), not_checked);
    }

    #[test]
    fn linux_green_and_windows_red_is_red_naming_windows() {
        let results = [result(Linux, Some(0), "abc"), result(Windows, Some(1), "abc")];
        check(&[Linux, Windows], &results, Red, &[Windows], &[]);
    }

    #[test]
    fn both_green_is_green() {
        let results = [result(Linux, Some(0), "abc"), result(Windows, Some(0), "abc")];
        check(&[Linux, Windows], &results, Green, &[], &[]);
    }

    #[test]
    fn windows_without_a_verdict_is_no_result_never_green() {
        let linux = result(Linux, Some(0), "abc");
        for windows in [
            None,
            Some(result(Windows, None, "abc")),
            Some(result(Windows, Some(0), "abd")),
        ] {
            let results: Vec<_> = [linux.clone()].into_iter().chain(windows).collect();
            check(&[Linux, Windows], &results, NoResult, &[], &[Windows]);
        }
    }

    #[test]
    fn linux_red_with_windows_missing_is_red_and_not_checked() {
        let results = [result(Linux, Some(1), "abc")];
        check(&[Linux, Windows], &results, Red, &[Linux], &[Windows]);
    }

    #[test]
    fn no_result_then_green_is_green() {
        let results = [
            result(Linux, Some(0), "abc"),
            result(Windows, None, "abc"),
            result(Windows, Some(0), "abc"),
        ];
        check(&[Linux, Windows], &results, Green, &[], &[]);
    }

    #[test]
    fn only_linux_required_and_green_is_green() {
        let results = [result(Linux, Some(0), "abc")];
        check(&[Linux], &results, Green, &[], &[]);
    }

    #[test]
    fn no_results_at_all_is_no_result() {
        check(&[Linux, Windows], &[], NoResult, &[], &[Linux, Windows]);
    }

    #[test]
    fn red_systems_outside_the_list_are_named_in_order_of_first_appearance() {
        let results = [
            result(Linux, Some(0), "abc"),
            result(Macos, Some(1), "abc"),
            result(Windows, Some(1), "abc"),
        ];
        check(&[Linux], &results, Red, &[Macos, Windows], &[]);
    }

    #[test]
    fn red_of_another_commit_is_ignored() {
        let results = [
            result(Linux, Some(0), "abc"),
            result(Windows, Some(0), "abc"),
            result(Windows, Some(1), "abd"),
        ];
        check(&[Linux, Windows], &results, Green, &[], &[]);
    }
}
