//! Share of green time of the main branch, with the not-checked state (R-105).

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kind::MAIN_STATE;
    use MainState::{Green, Red, Unknown};

    fn ms(state: MainState, at_ms: u64) -> EventView {
        EventView {
            unit: None,
            kind: MAIN_STATE.to_string(),
            at_ms,
            status: None,
            outcome: None,
            main_state: Some(state),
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
}
