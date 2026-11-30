//! Event view and waiting time per unit from status events (R-105).

use kapel_journal::Recorded;
use kapel_journal::state::STATUS_KIND;
use kapel_model::{RunOutcome, UnitStatus};
use std::collections::BTreeMap;

/// A plain view of a journal event: metrics work over it, so tests give times explicitly.
#[derive(Debug, Clone, PartialEq)]
pub struct EventView {
    pub unit: Option<String>,
    pub kind: String,
    pub at_ms: u64,
    /// The new status, for status events only.
    pub status: Option<UnitStatus>,
    pub outcome: Option<RunOutcome>,
}

impl From<&Recorded> for EventView {
    fn from(rec: &Recorded) -> Self {
        let e = rec.event();
        let status = (e.kind == STATUS_KIND)
            .then(|| e.data.as_ref()?.get("status").cloned())
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok());
        Self {
            unit: e.unit.clone(),
            kind: e.kind.clone(),
            at_ms: rec.at_ms(),
            status,
            outcome: e.outcome,
        }
    }
}

fn is_wait(status: UnitStatus) -> bool {
    matches!(status, UnitStatus::WaitsSlot | UnitStatus::WaitsAnswer)
}

/// Milliseconds each unit spent in waits_slot or waits_answer.
/// The next status event of the unit closes an interval; an open last one closes at `now_ms`.
pub fn waiting_per_unit(events: &[EventView], now_ms: u64) -> BTreeMap<String, u64> {
    let mut open: BTreeMap<&str, (UnitStatus, u64)> = BTreeMap::new();
    let mut total: BTreeMap<String, u64> = BTreeMap::new();
    let mut close = |unit: &str, (status, since): (UnitStatus, u64), end: u64| {
        if is_wait(status) {
            *total.entry(unit.to_string()).or_default() += end.saturating_sub(since);
        }
    };
    for e in events {
        if let (Some(unit), Some(status)) = (e.unit.as_deref(), e.status)
            && let Some(prev) = open.insert(unit, (status, e.at_ms))
        {
            close(unit, prev, e.at_ms);
        }
    }
    for (unit, prev) in open {
        close(unit, prev, now_ms);
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_journal::{Event, Journal, read_all};

    fn st(unit: &str, status: UnitStatus, at_ms: u64) -> EventView {
        EventView {
            unit: Some(unit.to_string()),
            kind: STATUS_KIND.to_string(),
            at_ms,
            status: Some(status),
            outcome: None,
        }
    }

    #[test]
    fn three_waiting_intervals_sum() {
        use UnitStatus::{Running, WaitsAnswer, WaitsSlot};
        let ev = [
            st("U-1", WaitsSlot, 0),
            st("U-1", Running, 10),
            st("U-1", WaitsAnswer, 20),
            st("U-1", Running, 25),
            st("U-1", WaitsSlot, 30),
            st("U-1", Running, 42),
        ];
        assert_eq!(waiting_per_unit(&ev, 1000).get("U-1"), Some(&27));
    }

    #[test]
    fn open_interval_closes_at_now_and_never_goes_negative() {
        let ev = [st("U-1", UnitStatus::WaitsSlot, 100)];
        assert_eq!(waiting_per_unit(&ev, 150).get("U-1"), Some(&50));
        assert_eq!(waiting_per_unit(&ev, 90).get("U-1"), Some(&0));
    }

    #[test]
    fn units_do_not_mix() {
        use UnitStatus::{Running, WaitsAnswer, WaitsSlot};
        let ev = [
            st("U-1", WaitsSlot, 0),
            st("U-2", WaitsAnswer, 5),
            st("U-1", Running, 10),
            st("U-2", Running, 40),
        ];
        let got = waiting_per_unit(&ev, 100);
        assert_eq!(got.get("U-1"), Some(&10));
        assert_eq!(got.get("U-2"), Some(&35));
    }

    #[test]
    fn view_reads_status_unit_and_kind_from_a_journal() {
        let dir = std::env::temp_dir().join(format!("kapel-waiting-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("j.jsonl");
        let mut journal = Journal::open(&path).unwrap();
        for (seq, status) in [(1, "waits_slot"), (2, "running")] {
            let event: Event = serde_json::from_value(serde_json::json!({
                "seq": seq, "kind": "status", "project": "kapel",
                "who": {"role": "program"}, "unit": "U-1",
                "data": { "status": status },
            }))
            .unwrap();
            journal.append(event).unwrap();
        }
        let views: Vec<EventView> = read_all(&path).unwrap().events.iter().map(EventView::from).collect();
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].status, Some(UnitStatus::WaitsSlot));
        assert_eq!(views[1].status, Some(UnitStatus::Running));
        assert!(
            views
                .iter()
                .all(|v| v.unit.as_deref() == Some("U-1") && v.kind == STATUS_KIND)
        );
    }
}
