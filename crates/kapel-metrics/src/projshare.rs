//! Project share: the share of all finished runs that belongs to each project (R-105).

use crate::{MetricValue, kind};
use kapel_journal::Recorded;
use std::collections::BTreeMap;

/// Share of runs per project; each item is the project name of one finished run, an empty name counts as "unknown".
pub fn project_share(finished_runs: &[String]) -> BTreeMap<String, MetricValue> {
    let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
    for name in finished_runs {
        let name = if name.is_empty() { "unknown" } else { name.as_str() };
        *counts.entry(name).or_insert(0) += 1;
    }
    let whole = finished_runs.len() as u64;
    counts
        .into_iter()
        .map(|(name, part)| (name.to_string(), MetricValue::Share { part, whole }))
        .collect()
}

/// The envelope project of every run_finished event, as is: the input of `project_share`.
pub fn finished_runs(events: &[Recorded]) -> Vec<String> {
    events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == kind::RUN_FINISHED)
        .map(|e| e.project.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testjournal::recorded;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn shares_add_up_to_the_whole() {
        let map = project_share(&names(&["a", "a", "b", "a"]));
        assert_eq!(map["a"], MetricValue::Share { part: 3, whole: 4 });
        assert_eq!(map["b"], MetricValue::Share { part: 1, whole: 4 });
        assert_eq!(map["a"].ratio(), Some(0.75));
        assert_eq!(map["b"].ratio(), Some(0.25));
    }

    #[test]
    fn empty_input_gives_empty_map() {
        assert!(project_share(&[]).is_empty());
    }

    #[test]
    fn empty_name_goes_to_unknown() {
        let map = project_share(&names(&["", "a"]));
        assert_eq!(map["unknown"], MetricValue::Share { part: 1, whole: 2 });
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn journal_run_finished_events_give_the_shares() {
        let events = recorded(
            "projshare-shares",
            &[
                (kind::RUN_FINISHED, "a", Some("r1"), None),
                (kind::RUN_STARTED, "b", Some("r2"), None),
                (kind::RUN_FINISHED, "b", Some("r2"), None),
                (kind::MERGE_FINISHED, "c", None, None),
                (kind::RUN_FINISHED, "a", Some("r3"), None),
                (kind::RUN_FINISHED, "", Some("r4"), None),
            ],
        );
        let runs = finished_runs(&events);
        assert_eq!(runs, names(&["a", "b", "a", ""]));
        let map = project_share(&runs);
        assert_eq!(map["a"], MetricValue::Share { part: 2, whole: 4 });
        assert_eq!(map["b"], MetricValue::Share { part: 1, whole: 4 });
        assert_eq!(map["unknown"], MetricValue::Share { part: 1, whole: 4 });
        assert_eq!(map.len(), 3);
    }

    #[test]
    fn journal_without_run_finished_gives_empty_map() {
        let events = recorded("projshare-none", &[(kind::RUN_STARTED, "a", Some("r1"), None)]);
        assert!(project_share(&finished_runs(&events)).is_empty());
    }

    #[test]
    fn order_does_not_matter() {
        assert_eq!(
            project_share(&names(&["a", "b", "a"])),
            project_share(&names(&["b", "a", "a"]))
        );
    }
}
