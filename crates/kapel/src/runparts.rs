//! A long suite is queued as parts of limited length; going parts are not interrupted (R-071, R-065).

use kapel_journal::Recorded;
use kapel_metrics::settings::Settings;
use kapel_runs::parts::{Part, TestCost, split};

const LIMIT_SETTING: &str = "run_part_secs";

/// The part-length limit in seconds as set; a zero is returned as it is and refused by `parts_of`.
pub fn limit_secs(settings: &Settings) -> u64 {
    let built_in = || Settings::default_of(LIMIT_SETTING);
    settings.get(LIMIT_SETTING).or_else(built_in).unwrap_or_default()
}

/// Splits the suite into parts within the limit of the settings.
pub fn parts_of(costs: &[TestCost], settings: &Settings) -> Result<Vec<Part>, String> {
    split(costs, limit_secs(settings)).map_err(|_| format!("setting {LIMIT_SETTING} must not be zero"))
}

/// The latest duration of each gate step of `project`, as the estimate of its next run.
/// No journal event carries a step name with a duration yet (`code_check` has the step and its exit
/// code only, `gate_result` the failed step names only), so the list is empty.
pub fn costs_from_events(_events: &[Recorded], _project: &str) -> Vec<TestCost> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn costs(items: &[(&str, u64)]) -> Vec<TestCost> {
        let one = |(name, est_secs): &(&str, u64)| TestCost {
            name: (*name).to_owned(),
            est_secs: *est_secs,
        };
        items.iter().map(one).collect()
    }

    fn limit(secs: u64) -> Settings {
        Settings::with_defaults(&[(LIMIT_SETTING, secs)])
    }

    #[test]
    fn long_suite_splits_into_parts_within_the_limit() -> Result<(), String> {
        assert_eq!(limit_secs(&Settings::default()), 120);
        let suite = costs(&[("a", 70), ("b", 60), ("c", 50), ("d", 40)]);
        let parts = parts_of(&suite, &Settings::default())?;
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|p| p.est_secs <= 120 && !p.oversized));
        assert_eq!(parts.iter().map(|p| p.tests.len()).sum::<usize>(), 4);
        Ok(())
    }

    #[test]
    fn oversized_test_is_flagged_and_not_cut() -> Result<(), String> {
        let parts = parts_of(&costs(&[("huge", 25)]), &limit(10))?;
        let whole = Part {
            tests: vec!["huge".to_owned()],
            est_secs: 25,
            oversized: true,
        };
        assert_eq!(parts, [whole]);
        Ok(())
    }

    #[test]
    fn zero_limit_is_an_error() {
        assert_eq!(limit_secs(&limit(0)), 0);
        assert!(parts_of(&costs(&[("a", 1)]), &limit(0)).is_err_and(|e| e.contains(LIMIT_SETTING)));
    }
}
