//! Waiting of short runs before they start: the mean time between queued and started (R-105).

use crate::MetricValue;
use crate::kind::{RUN_FINISHED, RUN_QUEUED, RUN_STARTED};
use kapel_journal::Recorded;
use std::collections::HashMap;

/// Times of one run in milliseconds; started and finished are unknown until they happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunTimes {
    pub run: String,
    pub queued_ms: u64,
    pub started_ms: Option<u64>,
    pub finished_ms: Option<u64>,
}

/// Times of the runs, keyed by (project, run), in order of first queueing. Only envelope fields are read.
/// Events without a run, and starts or finishes of a run that was never queued, are skipped.
pub fn run_times(events: &[Recorded]) -> Vec<RunTimes> {
    let mut runs: Vec<RunTimes> = Vec::new();
    let mut index: HashMap<(&str, &str), usize> = HashMap::new();
    for recorded in events {
        let event = recorded.event();
        let Some(id) = event.run.as_deref().filter(|id| !id.is_empty()) else {
            continue;
        };
        let key = (event.project.as_str(), id);
        let at = recorded.at_ms();
        if event.kind == RUN_QUEUED {
            index.entry(key).or_insert_with(|| {
                runs.push(RunTimes {
                    run: id.to_string(),
                    queued_ms: at,
                    started_ms: None,
                    finished_ms: None,
                });
                runs.len() - 1
            });
            continue;
        }
        let Some(run) = index.get(&key).and_then(|&i| runs.get_mut(i)) else {
            continue;
        };
        if event.kind == RUN_STARTED {
            run.started_ms.get_or_insert(at);
        } else if event.kind == RUN_FINISHED && run.started_ms.is_some() {
            run.finished_ms.get_or_insert(at);
        }
    }
    runs
}

/// Time from queued to started; a start before the queue time counts 0; None when not started.
pub fn wait_ms(run: &RunTimes) -> Option<u64> {
    run.started_ms.map(|s| s.saturating_sub(run.queued_ms))
}

/// A run is short when both times are known and it ran at most `limit_ms`.
pub fn is_short(run: &RunTimes, limit_ms: u64) -> bool {
    match (run.started_ms, run.finished_ms) {
        (Some(s), Some(f)) => f.saturating_sub(s) <= limit_ms,
        _ => false,
    }
}

/// Mean wait in ms over the short runs; NoData when there is none.
pub fn short_run_waiting(runs: &[RunTimes], limit_ms: u64) -> MetricValue {
    let waits: Vec<u64> = runs
        .iter()
        .filter(|r| is_short(r, limit_ms))
        .filter_map(wait_ms)
        .collect();
    if waits.is_empty() {
        return MetricValue::NoData;
    }
    MetricValue::Number(waits.iter().sum::<u64>() as f64 / waits.len() as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testjournal::recorded;

    #[test]
    fn journal_events_give_run_times() {
        let events = recorded(
            "times",
            &[
                (RUN_QUEUED, "p", Some("r"), None),
                (RUN_STARTED, "p", Some("r"), Some("d")),
                (RUN_FINISHED, "p", Some("r"), Some("d")),
            ],
        );
        let at: Vec<u64> = events.iter().map(Recorded::at_ms).collect();
        let runs = run_times(&events);
        assert_eq!(runs, [run("r", at[0], Some(at[1]), Some(at[2]))]);
        let wait = (at[1] - at[0]) as f64;
        assert_eq!(short_run_waiting(&runs, u64::MAX), MetricValue::Number(wait));
    }

    #[test]
    fn no_run_or_no_queue_is_skipped() {
        let events = recorded(
            "skipped",
            &[
                (RUN_QUEUED, "p", None, None),
                (RUN_QUEUED, "p", Some(""), None),
                (RUN_STARTED, "p", Some("r"), None),
                (RUN_FINISHED, "p", Some("r"), None),
            ],
        );
        let runs = run_times(&events);
        assert!(runs.is_empty());
        assert_eq!(short_run_waiting(&runs, u64::MAX), MetricValue::NoData);
    }

    #[test]
    fn same_run_id_in_two_projects_stays_apart() {
        let events = recorded(
            "projects",
            &[
                (RUN_QUEUED, "a", Some("r"), None),
                (RUN_QUEUED, "b", Some("r"), None),
                (RUN_STARTED, "b", Some("r"), None),
            ],
        );
        let at: Vec<u64> = events.iter().map(Recorded::at_ms).collect();
        let expected = [run("r", at[0], None, None), run("r", at[1], Some(at[2]), None)];
        assert_eq!(run_times(&events), expected);
    }

    fn run(name: &str, q: u64, s: Option<u64>, f: Option<u64>) -> RunTimes {
        RunTimes {
            run: name.to_string(),
            queued_ms: q,
            started_ms: s,
            finished_ms: f,
        }
    }

    #[test]
    fn mean_of_short_runs() {
        let runs = [
            run("a", 0, Some(100), Some(150)),
            run("b", 1000, Some(1300), Some(1400)),
        ];
        assert_eq!(short_run_waiting(&runs, 100), MetricValue::Number(200.0));
    }

    #[test]
    fn long_run_excluded() {
        let runs = [run("a", 0, Some(100), Some(150)), run("b", 0, Some(900), Some(5000))];
        assert_eq!(short_run_waiting(&runs, 100), MetricValue::Number(100.0));
    }

    #[test]
    fn unfinished_or_unstarted_excluded() {
        let runs = [run("a", 0, Some(100), None), run("b", 0, None, None)];
        assert_eq!(short_run_waiting(&runs, 100), MetricValue::NoData);
        assert_eq!(wait_ms(&runs[1]), None);
        assert!(!is_short(&runs[0], 100));
    }

    #[test]
    fn empty_is_no_data() {
        assert_eq!(short_run_waiting(&[], 100), MetricValue::NoData);
    }

    #[test]
    fn start_before_queue_counts_zero() {
        let r = run("a", 500, Some(400), Some(450));
        assert_eq!(wait_ms(&r), Some(0));
        assert_eq!(short_run_waiting(&[r], 100), MetricValue::Number(0.0));
    }
}
