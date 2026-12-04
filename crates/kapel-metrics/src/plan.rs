//! Plan change reading, plan volatility, plan growth, items without a parent, owner appeals and guard triggers (R-105).

use crate::kind::{GUARD_TRIGGER, OWNER_APPEAL, PLAN_CHANGE};
use crate::{EventView, MetricValue};
use serde_json::Value;

/// One change of the plan, read from the data of a plan_change event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanChange {
    Added { has_parent: bool },
    Removed,
    Changed,
}

impl PlanChange {
    /// Reads `data.change`; an unknown or missing value gives `None`.
    pub fn from_data(data: &Value) -> Option<Self> {
        match data.get("change")?.as_str()? {
            "added" => {
                let has_parent = match data.get("parent") {
                    Some(Value::String(p)) => !p.is_empty(),
                    Some(Value::Array(list)) => list.iter().any(|p| p.as_str().is_some_and(|p| !p.is_empty())),
                    _ => false,
                };
                Some(Self::Added { has_parent })
            }
            "removed" => Some(Self::Removed),
            "changed" => Some(Self::Changed),
            _ => None,
        }
    }
}

/// A half-open time window `[from_ms, to_ms)` over the event time; `from_ms >= to_ms` is empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub from_ms: u64,
    pub to_ms: u64,
}

impl Window {
    pub fn contains(&self, at_ms: u64) -> bool {
        self.from_ms <= at_ms && at_ms < self.to_ms
    }
}

fn plan_changes(events: &[EventView], window: Window) -> impl Iterator<Item = PlanChange> + '_ {
    events
        .iter()
        .filter(move |e| e.kind == PLAN_CHANGE && window.contains(e.at_ms))
        .filter_map(|e| e.plan)
}

/// Share of removed or changed events among the recognised plan_change events in the window (an unreadable change, `plan` of `None`, is left out); none counted is `NoData`.
pub fn plan_volatility(events: &[EventView], window: Window) -> MetricValue {
    let (mut part, mut whole) = (0, 0);
    for change in plan_changes(events, window) {
        whole += 1;
        part += u64::from(!matches!(change, PlanChange::Added { .. }));
    }
    match whole {
        0 => MetricValue::NoData,
        whole => MetricValue::Share { part, whole },
    }
}

/// Added minus removed plan items in the window.
pub fn plan_growth(events: &[EventView], window: Window) -> i64 {
    plan_changes(events, window)
        .map(|c| match c {
            PlanChange::Added { .. } => 1,
            PlanChange::Removed => -1,
            PlanChange::Changed => 0,
        })
        .sum()
}

/// Number of added events with no non-empty parent.
pub fn items_without_parent(events: &[EventView]) -> u64 {
    let orphan = |e: &&EventView| e.kind == PLAN_CHANGE && e.plan == Some(PlanChange::Added { has_parent: false });
    events.iter().filter(orphan).count() as u64
}

/// Number of events of one kind in the window.
pub fn count_kind(events: &[EventView], kind: &str, window: Window) -> u64 {
    let hit = |e: &&EventView| e.kind == kind && window.contains(e.at_ms);
    events.iter().filter(hit).count() as u64
}

/// Number of appeals to the owner in the window: inbox items added.
pub fn owner_appeals(events: &[EventView], window: Window) -> u64 {
    count_kind(events, OWNER_APPEAL, window)
}

/// Number of guard triggers in the window.
pub fn guard_triggers(events: &[EventView], window: Window) -> u64 {
    count_kind(events, GUARD_TRIGGER, window)
}

#[cfg(test)]
mod tests {
    use super::*;
    use PlanChange::{Added, Changed, Removed};

    const ALL: Window = Window { from_ms: 0, to_ms: 100 };

    fn ev(kind: &str, at_ms: u64, plan: Option<PlanChange>) -> EventView {
        EventView {
            project: "p".to_string(),
            unit: None,
            kind: kind.to_string(),
            at_ms,
            status: None,
            outcome: None,
            main_state: None,
            release_failed: None,
            role: None,
            plan,
        }
    }

    fn plan(at_ms: u64, change: PlanChange) -> EventView {
        ev(PLAN_CHANGE, at_ms, Some(change))
    }

    #[test]
    fn reads_the_change_and_the_parent_of_added() {
        let read = |v: Value| PlanChange::from_data(&v);
        let empty = serde_json::json!({"change": "added", "parent": ""});
        let named = serde_json::json!({"change": "added", "parent": "U-1"});
        let none = serde_json::json!({"change": "added"});
        assert_eq!(read(empty), Some(Added { has_parent: false }));
        assert_eq!(read(named), Some(Added { has_parent: true }));
        assert_eq!(read(none), Some(Added { has_parent: false }));
        assert_eq!(read(serde_json::json!({"change": "removed"})), Some(Removed));
        assert_eq!(read(serde_json::json!({"change": "changed"})), Some(Changed));
        assert_eq!(read(serde_json::json!({"change": "moved"})), None);
        assert_eq!(read(serde_json::json!({})), None);
        assert_eq!(read(serde_json::json!({"change": 7})), None);
    }

    #[test]
    fn parent_may_be_a_list_of_strings() {
        let parent = |p: Value| PlanChange::from_data(&serde_json::json!({"change": "added", "parent": p}));
        assert_eq!(parent(serde_json::json!(["P-1"])), Some(Added { has_parent: true }));
        assert_eq!(parent(serde_json::json!(["", "P-2"])), Some(Added { has_parent: true }));
        assert_eq!(parent(serde_json::json!([])), Some(Added { has_parent: false }));
        assert_eq!(parent(serde_json::json!([""])), Some(Added { has_parent: false }));
        assert_eq!(parent(serde_json::json!(7)), Some(Added { has_parent: false }));
        assert_eq!(parent(serde_json::json!([7, null])), Some(Added { has_parent: false }));
    }

    #[test]
    fn two_changed_of_four_is_half() {
        let added = Added { has_parent: true };
        let evs = [plan(1, added), plan(2, Changed), plan(3, Removed), plan(4, added)];
        assert_eq!(plan_volatility(&evs, ALL).ratio(), Some(0.5));
    }

    #[test]
    fn unreadable_change_is_left_out_of_the_share() {
        let added = Added { has_parent: true };
        let known = [plan(1, added), plan(2, Changed)];
        let with_unreadable = [plan(1, added), ev(PLAN_CHANGE, 2, None), plan(3, Changed)];
        assert_eq!(plan_volatility(&with_unreadable, ALL), plan_volatility(&known, ALL));
        assert_eq!(plan_volatility(&known, ALL), MetricValue::Share { part: 1, whole: 2 });
        assert_eq!(plan_volatility(&[ev(PLAN_CHANGE, 1, None)], ALL), MetricValue::NoData);
    }

    #[test]
    fn window_includes_from_and_excludes_to() {
        let evs = [plan(10, Removed), plan(20, Removed)];
        let w = Window { from_ms: 10, to_ms: 20 };
        assert_eq!(plan_growth(&evs, w), -1);
        assert_eq!(plan_volatility(&evs, w), MetricValue::Share { part: 1, whole: 1 });
    }

    #[test]
    fn empty_window_gives_no_data_and_zero() {
        let evs = [plan(5, Removed), ev(GUARD_TRIGGER, 5, None), ev(OWNER_APPEAL, 5, None)];
        let w = Window { from_ms: 5, to_ms: 5 };
        assert_eq!(plan_volatility(&evs, w), MetricValue::NoData);
        assert_eq!(plan_growth(&evs, w), 0);
        assert_eq!(guard_triggers(&evs, w), 0);
        assert_eq!(owner_appeals(&evs, w), 0);
        assert_eq!(plan_volatility(&[], ALL), MetricValue::NoData);
    }

    #[test]
    fn growth_can_be_negative() {
        let evs = [plan(1, Removed), plan(2, Removed), plan(3, Added { has_parent: true })];
        assert_eq!(plan_growth(&evs, ALL), -1);
    }

    #[test]
    fn added_without_a_parent_is_counted() {
        let evs = [
            plan(1, Added { has_parent: false }),
            plan(2, Added { has_parent: true }),
        ];
        assert_eq!(items_without_parent(&evs), 1);
    }

    #[test]
    fn appeals_and_triggers_count_only_their_own_kind() {
        let evs = [
            ev(OWNER_APPEAL, 1, None),
            ev(GUARD_TRIGGER, 2, None),
            ev(GUARD_TRIGGER, 3, None),
            ev("note", 4, None),
        ];
        assert_eq!(owner_appeals(&evs, ALL), 1);
        assert_eq!(guard_triggers(&evs, ALL), 2);
        assert_eq!(count_kind(&evs, "note", ALL), 1);
    }
}
