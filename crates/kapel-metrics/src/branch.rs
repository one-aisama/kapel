//! Share of green time of the main branch, with the not-checked state (R-105).

use crate::kind::MAIN_MOVE_STARTED;
use crate::{EventView, MetricValue};
use serde::{Deserialize, Serialize};

/// State of the main branch as the journal tells it; unknown means not checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MainState {
    Green,
    Red,
    Unknown,
}

/// Milliseconds spent in (green, red, unknown), from the first state event to `now_ms`.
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

/// Green share of the whole span; any unknown time, or merges with no state at all, make it `NotChecked`;
/// neither states nor merges is `NoData`.
pub fn green_share(events: &[EventView], now_ms: u64) -> MetricValue {
    match durations(events, now_ms) {
        None if events.iter().any(|e| e.kind == MAIN_MOVE_STARTED) => MetricValue::NotChecked,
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

/// Share of releases judged bad and rolled back: restored over released, never above the whole; no release is `NoData`.
pub fn failed_release_share(events: &[EventView]) -> MetricValue {
    let count = |failed| events.iter().filter(|e| e.release_failed == Some(failed)).count() as u64;
    match count(false) {
        0 => MetricValue::NoData,
        whole => MetricValue::Share {
            part: count(true).min(whole),
            whole,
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
    use crate::kind::{MAIN_STATE, VERSION_RELEASED};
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

    #[test]
    fn merges_without_any_state_are_not_checked() {
        let merge = EventView {
            kind: MAIN_MOVE_STARTED.to_string(),
            main_state: None,
            ..ms(Green, 0)
        };
        assert_eq!(green_share(std::slice::from_ref(&merge), 10), MetricValue::NotChecked);
        assert_eq!(green_share(&[merge, ms(Green, 5)], 10).ratio(), Some(1.0));
    }

    fn rel(failed: bool) -> EventView {
        EventView {
            kind: VERSION_RELEASED.to_string(),
            release_failed: Some(failed),
            ..ms(Green, 0)
        }
    }

    #[test]
    fn failed_release_share_is_restored_over_released() {
        let ev = [rel(false), rel(false), rel(true)];
        assert_eq!(failed_release_share(&ev).ratio(), Some(0.5));
        let more = [rel(false), rel(true), rel(true)];
        assert_eq!(failed_release_share(&more), MetricValue::Share { part: 1, whole: 1 });
        assert_eq!(failed_release_share(&[rel(true)]), MetricValue::NoData);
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
