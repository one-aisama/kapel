//! Wave start and end events and stalled-item detection (R-049).

use crate::types::Item;
use kapel_model::{ItemStatus, Role, UnitStatus};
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

/// What the center records for an item at the end of a wave (R-043); the journal name is snake_case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemOutcome {
    Continue,
    CutFiner,
    Override,
    Withdraw,
    Defer,
}

/// Why an outcome is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutcomeError {
    OwnerWordRequired,
    ReasonRequired,
    RoleNotAllowed,
}

/// Checks who may record an outcome and what it needs: the owner's word for badge items, a reason for technical ones.
pub fn check_outcome(
    item: &Item,
    outcome: ItemOutcome,
    who: Role,
    owner_word: bool,
    reason: &str,
) -> Result<(), OutcomeError> {
    if matches!(who, Role::Executor | Role::Reviewer) {
        return Err(OutcomeError::RoleNotAllowed);
    }
    if matches!(outcome, ItemOutcome::Continue | ItemOutcome::CutFiner) {
        return Ok(());
    }
    if item.view {
        return owner_word.then_some(()).ok_or(OutcomeError::OwnerWordRequired);
    }
    if reason.trim().is_empty() {
        return Err(OutcomeError::ReasonRequired);
    }
    Ok(())
}

/// Item status that an outcome leads to; `None` for Override, which keeps the old wording in history.
pub fn outcome_status(outcome: ItemOutcome) -> Option<ItemStatus> {
    match outcome {
        ItemOutcome::Continue => Some(ItemStatus::InProgress),
        ItemOutcome::CutFiner => Some(ItemStatus::Detailed),
        ItemOutcome::Override => None,
        ItemOutcome::Withdraw => Some(ItemStatus::Dropped),
        ItemOutcome::Defer => Some(ItemStatus::Postponed),
    }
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
    fn ended_when_all_final_includes_dropped_and_rolled_back() {
        let units = [unit("U-1", UnitStatus::Dropped), unit("U-2", UnitStatus::RolledBack)];
        assert!(wave_ended(&units, false));
    }

    #[test]
    fn wave_event_kind_serializes_to_started_and_ended() -> Result<(), toml::ser::Error> {
        assert_eq!(
            toml::Value::try_from(WaveEventKind::Started)?,
            toml::Value::String("started".to_string())
        );
        assert_eq!(
            toml::Value::try_from(WaveEventKind::Ended)?,
            toml::Value::String("ended".to_string())
        );
        Ok(())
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

    fn item(view: bool) -> Item {
        Item {
            id: "P-1".to_string(),
            title: "t".to_string(),
            parent: vec![],
            wave: 1,
            unclear: false,
            view,
        }
    }

    use ItemOutcome::*;
    const ALL: [ItemOutcome; 5] = [Continue, CutFiner, Override, Withdraw, Defer];

    #[test]
    fn technical_item_accepts_all_five_with_reason() {
        let it = item(false);
        for o in ALL {
            assert_eq!(check_outcome(&it, o, Role::Center, false, "because"), Ok(()));
        }
    }

    #[test]
    fn badge_item_strong_outcomes_need_the_word() {
        let it = item(true);
        for o in [Override, Withdraw, Defer] {
            let refused = check_outcome(&it, o, Role::Center, false, "");
            assert_eq!(refused, Err(OutcomeError::OwnerWordRequired));
            assert_eq!(check_outcome(&it, o, Role::Center, true, ""), Ok(()));
        }
    }

    #[test]
    fn badge_item_cut_finer_and_continue_pass_without_word() {
        let it = item(true);
        for o in [CutFiner, Continue] {
            assert_eq!(check_outcome(&it, o, Role::Center, false, ""), Ok(()));
        }
    }

    #[test]
    fn blank_reason_is_refused_on_technical_item() {
        let it = item(false);
        for o in [Override, Withdraw, Defer] {
            for reason in ["", "   "] {
                let refused = check_outcome(&it, o, Role::Center, false, reason);
                assert_eq!(refused, Err(OutcomeError::ReasonRequired));
            }
        }
        assert_eq!(check_outcome(&it, Continue, Role::Center, false, ""), Ok(()));
        assert_eq!(check_outcome(&it, CutFiner, Role::Center, false, ""), Ok(()));
    }

    #[test]
    fn executor_and_reviewer_are_refused() {
        for who in [Role::Executor, Role::Reviewer] {
            for it in [item(true), item(false)] {
                for o in ALL {
                    let refused = check_outcome(&it, o, who, true, "because");
                    assert_eq!(refused, Err(OutcomeError::RoleNotAllowed));
                }
            }
        }
    }

    #[test]
    fn outcome_status_of_all_five() {
        assert_eq!(outcome_status(Continue), Some(ItemStatus::InProgress));
        assert_eq!(outcome_status(CutFiner), Some(ItemStatus::Detailed));
        assert_eq!(outcome_status(Override), None);
        assert_eq!(outcome_status(Withdraw), Some(ItemStatus::Dropped));
        assert_eq!(outcome_status(Defer), Some(ItemStatus::Postponed));
    }
}
