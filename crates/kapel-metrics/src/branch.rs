//! Share of green time of the main branch, with the not-checked state (R-105).

use crate::kind::RELEASE;
use crate::{EventView, MetricValue};
use serde::{Deserialize, Serialize};

/// State of the main branch in a `main_state` event; unknown means not checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MainState {
    Green,
    Red,
    Unknown,
}

/// Milliseconds spent in (green, red, unknown), from the first main_state event to `now_ms`.
fn durations(events: &[EventView], now_ms: u64) -> Option<[u64; 3]> {
    let mut total = [0u64; 3];
    let mut open: Option<(MainState, u64)> = None;
    let mut add = |(state, since): (MainState, u64), end: u64| {
        total[state as usize] += end.saturating_sub(since);
    };
    for e in events {
        if let Some(state) = e.main_state
            && let Some(prev) = open.replace((state, e.at_ms))
        {
            add(prev, e.at_ms);
        }
    }
    add(open?, now_ms);
    Some(total)
}

/// Green share of the whole span; any unknown time makes it `NotChecked`, no events `NoData`.
pub fn green_share(events: &[EventView], now_ms: u64) -> MetricValue {
    match durations(events, now_ms) {
        None => MetricValue::NoData,
        Some([_, _, unknown]) if unknown > 0 => MetricValue::NotChecked,
        Some([green, red, _]) => share(green, red),
    }
}

/// Green share over known time only (green plus red); unknown time is ignored.
pub fn green_share_known(events: &[EventView], now_ms: u64) -> MetricValue {
    durations(events, now_ms).map_or(MetricValue::NoData, |[green, red, _]| share(green, red))
}

fn share(green: u64, red: u64) -> MetricValue {
    match green + red {
        0 => MetricValue::NoData,
        whole => MetricValue::Share { part: green, whole },
    }
}

/// Share of release events that failed; no releases is `NoData`, an unknown result is skipped.
pub fn failed_release_share(events: &[EventView]) -> MetricValue {
    let results: Vec<bool> = events
        .iter()
        .filter(|e| e.kind == RELEASE)
        .filter_map(|e| e.release_failed)
        .collect();
    match results.len() {
        0 => MetricValue::NoData,
        whole => MetricValue::Share {
            part: results.iter().filter(|f| **f).count() as u64,
            whole: whole as u64,
        },
    }
}

/// Milliseconds from each red event to the next green one; unknown does not end a red interval.
/// An interval that is still red is not listed.
pub fn recovery_times(events: &[EventView]) -> Vec<u64> {
    let mut times = Vec::new();
    let mut red_since: Option<u64> = None;
    for e in events {
        match e.main_state {
            Some(MainState::Red) => {
                red_since.get_or_insert(e.at_ms);
            }
            Some(MainState::Green) => {
                if let Some(since) = red_since.take() {
                    times.push(e.at_ms.saturating_sub(since));
                }
            }
            _ => {}
        }
    }
    times
}

/// Mean recovery time in milliseconds, or `NoData` when nothing recovered.
pub fn mean_recovery(events: &[EventView]) -> MetricValue {
    let times = recovery_times(events);
    if times.is_empty() {
        return MetricValue::NoData;
    }
    MetricValue::Number(times.iter().sum::<u64>() as f64 / times.len() as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kind::MAIN_STATE;
    use MainState::{Green, Red, Unknown};

    fn ms(state: MainState, at_ms: u64) -> EventView {
        EventView {
            project: "p".to_string(),
            unit: None,
            kind: MAIN_STATE.to_string(),
            at_ms,
            status: None,
            outcome: None,
            main_state: Some(state),
            release_failed: None,
            role: None,
            plan: None,
        }
    }

    #[test]
    fn green_then_red_gives_known_share() {
        let ev = [ms(Green, 0), ms(Red, 60_000)];
        let want = MetricValue::Share {
            part: 60_000,
            whole: 100_000,
        };
        assert_eq!(green_share(&ev, 100_000), want);
        assert_eq!(green_share_known(&ev, 100_000).ratio(), Some(0.6));
    }

    #[test]
    fn unknown_interval_is_not_checked_but_ignored_when_known_only() {
        let ev = [ms(Green, 0), ms(Unknown, 50), ms(Red, 70), ms(Green, 80)];
        assert_eq!(green_share(&ev, 100), MetricValue::NotChecked);
        let want = MetricValue::Share { part: 70, whole: 80 };
        assert_eq!(green_share_known(&ev, 100), want);
    }

    #[test]
    fn no_events_or_no_known_time_is_no_data() {
        assert_eq!(green_share(&[], 10), MetricValue::NoData);
        assert_eq!(green_share_known(&[], 10), MetricValue::NoData);
        let ev = [ms(Unknown, 0)];
        assert_eq!(green_share_known(&ev, 10), MetricValue::NoData);
        assert_eq!(green_share_known(&[ms(Green, 5)], 5), MetricValue::NoData);
    }

    fn rel(result: Option<bool>) -> EventView {
        EventView {
            kind: RELEASE.to_string(),
            release_failed: result,
            ..ms(Green, 0)
        }
    }

    #[test]
    fn failed_release_share_counts_known_results() {
        let ev = [rel(Some(false)), rel(Some(true)), rel(None)];
        assert_eq!(failed_release_share(&ev).ratio(), Some(0.5));
        assert_eq!(failed_release_share(&[rel(None)]), MetricValue::NoData);
        assert_eq!(failed_release_share(&[]), MetricValue::NoData);
    }

    #[test]
    fn recovery_runs_from_red_to_green_through_unknown() {
        let ev = [ms(Green, 0), ms(Red, 10), ms(Unknown, 20), ms(Green, 50)];
        assert_eq!(recovery_times(&ev), vec![40]);
        assert_eq!(mean_recovery(&ev), MetricValue::Number(40.0));
    }

    #[test]
    fn repeated_red_keeps_the_first_and_two_intervals_average() {
        let ev = [ms(Red, 0), ms(Green, 10), ms(Red, 20), ms(Red, 25), ms(Green, 50)];
        assert_eq!(recovery_times(&ev), vec![10, 30]);
        assert_eq!(mean_recovery(&ev), MetricValue::Number(20.0));
    }

    #[test]
    fn unfinished_red_is_not_listed_and_no_events_is_no_data() {
        let ev = [ms(Red, 10), ms(Green, 30), ms(Red, 40)];
        assert_eq!(recovery_times(&ev), vec![20]);
        assert!(recovery_times(&[ms(Red, 1)]).is_empty());
        assert_eq!(mean_recovery(&[]), MetricValue::NoData);
    }
}
