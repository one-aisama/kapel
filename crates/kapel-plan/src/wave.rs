//! Wave start and end events and stalled-item detection (R-049).

use kapel_model::UnitStatus;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Kind of a wave event; the journal name is snake_case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaveEventKind {
    Started,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaveEvent {
    pub kind: WaveEventKind,
    pub wave: u32,
}

/// A wave starts with a number when the near plan has units; otherwise there is no event.
pub fn wave_started(wave_no: u32, near_plan_units: &[String]) -> Option<WaveEvent> {
    if near_plan_units.is_empty() {
        return None;
    }
    Some(WaveEvent {
        kind: WaveEventKind::Started,
        wave: wave_no,
    })
}

/// A wave ends by the center record or when every unit has a final status.
pub fn wave_ended(units: &[(String, UnitStatus)], center_end_record: bool) -> bool {
    if center_end_record {
        return true;
    }
    !units.is_empty()
        && units.iter().all(|(_, status)| {
            matches!(
                status,
                UnitStatus::Done | UnitStatus::Dropped | UnitStatus::Stuck | UnitStatus::RolledBack
            )
        })
}

/// Item ids stalled for at least `threshold` waves (0 counts as 1), sorted.
pub fn stalled_items(history: &HashMap<String, u32>, threshold: u32) -> Vec<String> {
    let threshold = threshold.max(1);
    let mut ids: Vec<String> = history
        .iter()
        .filter(|(_, waves)| **waves >= threshold)
        .map(|(id, _)| id.clone())
        .collect();
    ids.sort();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(id: &str, status: UnitStatus) -> (String, UnitStatus) {
        (id.to_string(), status)
    }

    #[test]
    fn started_with_number_and_none_when_empty() {
        let near = vec!["U-1".to_string()];
        let event = wave_started(3, &near);
        assert_eq!(
            event,
            Some(WaveEvent {
                kind: WaveEventKind::Started,
                wave: 3
            })
        );
        assert_eq!(wave_started(3, &[]), None);
    }

    #[test]
    fn ended_when_all_final_not_when_running() {
        let done = [unit("U-1", UnitStatus::Done), unit("U-2", UnitStatus::Stuck)];
        assert!(wave_ended(&done, false));
        let mixed = [unit("U-1", UnitStatus::Done), unit("U-2", UnitStatus::Running)];
        assert!(!wave_ended(&mixed, false));
    }

    #[test]
    fn ended_by_center_record_and_empty_list() {
        let mixed = [unit("U-1", UnitStatus::Running)];
        assert!(wave_ended(&mixed, true));
        assert!(!wave_ended(&[], false));
        assert!(wave_ended(&[], true));
    }

    #[test]
    fn stalled_at_threshold_sorted() {
        let history: HashMap<String, u32> = [("b", 2), ("a", 3), ("c", 1)]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        assert_eq!(stalled_items(&history, 2), vec!["a", "b"]);
        assert_eq!(stalled_items(&history, 0), vec!["a", "b", "c"]);
    }
}
