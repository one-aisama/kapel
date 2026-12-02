//! Orders the waiting runs with a rule read from the settings at every call (R-066, R-072).

use std::collections::BTreeMap;

use kapel_metrics::settings::{PROJECT_WEIGHT_PREFIX, Settings};
use kapel_runs::list::RunList;
use kapel_runs::order::{OrderRule, order};
use kapel_runs::run::{ProjectId, RunId};

/// The rule of the current settings for `projects`; a weight of 0 is refused with the project named.
pub fn rule_from_settings(settings: &Settings, projects: &[String]) -> Result<OrderRule, String> {
    let weight = |p: &String| {
        let w = settings.get(&format!("{PROJECT_WEIGHT_PREFIX}{p}")).unwrap_or(1);
        u32::try_from(w).map_err(|_| format!("weight of project {p} is too large"))
    };
    let mut weights = BTreeMap::new();
    for p in projects {
        weights.insert(ProjectId(p.clone()), weight(p)?);
    }
    let aging = settings.get("run_aging_secs").unwrap_or(600);
    OrderRule::new(weights, aging).map_err(|e| format!("weight of project {} must be at least 1", e.0.0))
}

/// The waiting runs in the order they should start.
pub fn next_waiting(list: &RunList, now: u64, rule: &OrderRule) -> Vec<RunId> {
    order(list.runs(), now, rule)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_runs::list::Run;
    use kapel_runs::run::{Requirements, RunKind};

    fn queued(runs: &[(u64, &str, u64)]) -> RunList {
        let mut list = RunList::default();
        for (id, project, at) in runs {
            list.enqueue(Run {
                id: RunId(*id),
                project: ProjectId((*project).to_owned()),
                kind: RunKind::Short,
                requirements: Requirements::default(),
                enqueued_at: *at,
            });
        }
        list
    }

    fn ids(v: Vec<RunId>) -> Vec<u64> {
        v.into_iter().map(|r| r.0).collect()
    }

    fn projects() -> Vec<String> {
        vec!["a".to_owned(), "b".to_owned()]
    }

    #[test]
    fn a_changed_weight_changes_the_order_between_two_calls() -> Result<(), String> {
        let list = queued(&[(1, "a", 0), (2, "a", 0), (3, "b", 0), (4, "b", 0)]);
        let mut settings = Settings::default();
        let rule = rule_from_settings(&settings, &projects())?;
        assert_eq!(ids(next_waiting(&list, 1, &rule)), [1, 3, 2, 4]);
        settings
            .change("project_weight_b", 3, "owner", "more for b", 1)
            .map_err(|e| e.to_string())?;
        let rule = rule_from_settings(&settings, &projects())?;
        assert_eq!(ids(next_waiting(&list, 1, &rule)), [3, 4, 1, 2]);
        Ok(())
    }

    #[test]
    fn a_run_waiting_past_the_threshold_goes_first() -> Result<(), String> {
        let list = queued(&[(1, "a", 0), (2, "b", 590)]);
        let rule = rule_from_settings(&Settings::default(), &projects())?;
        assert_eq!(ids(next_waiting(&list, 600, &rule)), [1, 2]);
        assert_eq!(
            ids(next_waiting(&queued(&[(1, "a", 595), (2, "b", 0)]), 601, &rule)),
            [2, 1]
        );
        Ok(())
    }

    #[test]
    fn a_zero_weight_is_refused_with_the_project() -> Result<(), String> {
        let mut settings = Settings::default();
        settings
            .change("project_weight_b", 0, "owner", "pause b", 1)
            .map_err(|e| e.to_string())?;
        let err = rule_from_settings(&settings, &projects()).err();
        assert!(err.is_some_and(|e| e.contains('b')));
        Ok(())
    }
}
