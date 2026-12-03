//! Event view, waiting time, attempts and rework share per unit (R-105).

use crate::MetricValue;
use crate::branch::MainState;
use crate::kind::{
    MAIN_STATE, PLAN_CHANGE, RUN_FINISHED, SNAPSHOT_GREEN, SNAPSHOT_RED, STATUS, VERSION_RELEASED, VERSION_RESTORED,
};
use crate::plan::PlanChange;
use kapel_journal::Recorded;
use kapel_model::{Role, RunOutcome, UnitStatus};
use std::collections::{BTreeMap, BTreeSet};

/// A plain view of a journal event: metrics work over it, so tests give times explicitly.
#[derive(Debug, Clone, PartialEq)]
pub struct EventView {
    pub project: String,
    pub unit: Option<String>,
    pub kind: String,
    pub at_ms: u64,
    /// The new status, for status events only.
    pub status: Option<UnitStatus>,
    pub outcome: Option<RunOutcome>,
    /// The main branch state, for snapshot_green, snapshot_red and main_state events only.
    pub main_state: Option<MainState>,
    /// For release events only: false for version_released, true for version_restored (judged bad).
    pub release_failed: Option<bool>,
    /// Who made the event.
    pub role: Option<Role>,
    /// The plan change, for plan_change events with a known change only.
    pub plan: Option<PlanChange>,
}

impl From<&Recorded> for EventView {
    fn from(rec: &Recorded) -> Self {
        let e = rec.event();
        let status = (e.kind == STATUS)
            .then(|| e.data.as_ref()?.get("status").cloned())
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok());
        let main_state = match e.kind.as_str() {
            SNAPSHOT_GREEN => Some(MainState::Green),
            SNAPSHOT_RED => Some(MainState::Red),
            MAIN_STATE => e
                .data
                .as_ref()
                .and_then(|d| d.get("state").cloned())
                .and_then(|v| serde_json::from_value(v).ok()),
            _ => None,
        };
        let release_failed = match e.kind.as_str() {
            VERSION_RELEASED => Some(false),
            VERSION_RESTORED => Some(true),
            _ => None,
        };
        let plan = (e.kind == PLAN_CHANGE)
            .then(|| PlanChange::from_data(e.data.as_ref()?))
            .flatten();
        Self {
            project: e.project.clone(),
            unit: e.unit.clone(),
            kind: e.kind.clone(),
            at_ms: rec.at_ms(),
            status,
            outcome: e.outcome,
            main_state,
            release_failed,
            role: Some(e.who.role),
            plan,
        }
    }
}

fn is_wait(status: UnitStatus) -> bool {
    matches!(status, UnitStatus::WaitsSlot | UnitStatus::WaitsAnswer)
}

/// Milliseconds each unit (keyed by project and unit id) spent in waits_slot or waits_answer.
/// The next status event of the unit closes an interval; an open last one closes at `now_ms`.
pub fn waiting_per_unit(events: &[EventView], now_ms: u64) -> BTreeMap<(String, String), u64> {
    let mut open: BTreeMap<(&str, &str), (UnitStatus, u64)> = BTreeMap::new();
    let mut total: BTreeMap<(String, String), u64> = BTreeMap::new();
    let mut close = |key: (&str, &str), (status, since): (UnitStatus, u64), end: u64| {
        if is_wait(status) {
            let owned = (key.0.to_string(), key.1.to_string());
            *total.entry(owned).or_default() += end.saturating_sub(since);
        }
    };
    for e in events {
        if let (Some(unit), Some(status)) = (e.unit.as_deref(), e.status)
            && let Some(prev) = open.insert((e.project.as_str(), unit), (status, e.at_ms))
        {
            close((e.project.as_str(), unit), prev, e.at_ms);
        }
    }
    for (unit, prev) in open {
        close(unit, prev, now_ms);
    }
    total
}

/// Attempts per project and unit: `run_finished` events whose outcome counts as an attempt (no result does not, R-064).
pub fn attempts_per_unit(events: &[EventView]) -> BTreeMap<(String, String), u32> {
    let mut total = BTreeMap::new();
    for e in events {
        if e.kind == RUN_FINISHED
            && let (Some(unit), Some(outcome)) = (&e.unit, e.outcome)
            && outcome.counts_as_attempt()
        {
            *total.entry((e.project.clone(), unit.clone())).or_default() += 1;
        }
    }
    total
}

/// Share of units running again at any later point after at_gate or in_merge_queue, over units that ever ran.
pub fn rework_share(events: &[EventView]) -> MetricValue {
    let mut gated = BTreeSet::new();
    let (mut ran, mut reworked) = (BTreeSet::new(), BTreeSet::new());
    for e in events {
        let (Some(unit), Some(status)) = (e.unit.as_deref(), e.status) else {
            continue;
        };
        let unit = (e.project.as_str(), unit);
        match status {
            UnitStatus::Running => {
                ran.insert(unit);
                if gated.contains(&unit) {
                    reworked.insert(unit);
                }
            }
            UnitStatus::AtGate | UnitStatus::InMergeQueue => {
                gated.insert(unit);
            }
            _ => {}
        }
    }
    match ran.len() {
        0 => MetricValue::NoData,
        n => MetricValue::Share {
            part: reworked.len() as u64,
            whole: n as u64,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_journal::{Event, Journal, read_all};

    /// Temp folder removed when dropped, so a test leaves nothing behind.
    struct TmpDir(std::path::PathBuf);

    impl TmpDir {
        /// Makes `<temp>/kapel-<name>-<pid>`, emptied first.
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("kapel-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl std::ops::Deref for TmpDir {
        type Target = std::path::Path;

        fn deref(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TmpDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn k(unit: &str) -> (String, String) {
        ("p".to_string(), unit.to_string())
    }

    fn st(unit: &str, status: UnitStatus, at_ms: u64) -> EventView {
        EventView {
            project: "p".to_string(),
            unit: Some(unit.to_string()),
            kind: STATUS.to_string(),
            at_ms,
            status: Some(status),
            outcome: None,
            main_state: None,
            release_failed: None,
            role: None,
            plan: None,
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
        assert_eq!(waiting_per_unit(&ev, 1000).get(&k("U-1")), Some(&27));
    }

    #[test]
    fn open_interval_closes_at_now_and_never_goes_negative() {
        let ev = [st("U-1", UnitStatus::WaitsSlot, 100)];
        assert_eq!(waiting_per_unit(&ev, 150).get(&k("U-1")), Some(&50));
        assert_eq!(waiting_per_unit(&ev, 90).get(&k("U-1")), Some(&0));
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
        assert_eq!(got.get(&k("U-1")), Some(&10));
        assert_eq!(got.get(&k("U-2")), Some(&35));
    }

    fn run(unit: &str, outcome: RunOutcome) -> EventView {
        EventView {
            project: "p".to_string(),
            unit: Some(unit.to_string()),
            kind: RUN_FINISHED.to_string(),
            at_ms: 0,
            status: None,
            outcome: Some(outcome),
            main_state: None,
            release_failed: None,
            role: None,
            plan: None,
        }
    }

    #[test]
    fn no_result_is_not_an_attempt() {
        let ev = [
            run("U-1", RunOutcome::Red),
            run("U-1", RunOutcome::NoResult),
            run("U-1", RunOutcome::Green),
            run("U-2", RunOutcome::NoResult),
        ];
        let got = attempts_per_unit(&ev);
        assert_eq!(got.get(&k("U-1")), Some(&2));
        assert_eq!(got.get(&k("U-2")), None);
    }

    #[test]
    fn return_to_running_after_the_gate_is_rework() {
        use UnitStatus::{AtGate, Done, Running};
        let ev = [
            st("U-1", Running, 0),
            st("U-1", AtGate, 1),
            st("U-1", Running, 2),
            st("U-1", Done, 3),
            st("U-2", Running, 4),
            st("U-2", AtGate, 5),
            st("U-2", Done, 6),
        ];
        assert_eq!(rework_share(&ev), MetricValue::Share { part: 1, whole: 2 });
    }

    #[test]
    fn merge_queue_then_running_is_rework() {
        use UnitStatus::{InMergeQueue, Running};
        let ev = [st("U-1", Running, 0), st("U-1", InMergeQueue, 1), st("U-1", Running, 2)];
        assert_eq!(rework_share(&ev), MetricValue::Share { part: 1, whole: 1 });
    }

    #[test]
    fn return_through_a_wait_is_rework() {
        use UnitStatus::{AtGate, Running, WaitsSlot};
        let ev = [
            st("U-1", Running, 0),
            st("U-1", AtGate, 1),
            st("U-1", WaitsSlot, 2),
            st("U-1", Running, 3),
        ];
        assert_eq!(rework_share(&ev), MetricValue::Share { part: 1, whole: 1 });
    }

    #[test]
    fn return_through_rolled_back_is_rework() {
        use UnitStatus::{AtGate, RolledBack, Running};
        let ev = [
            st("U-1", Running, 0),
            st("U-1", AtGate, 1),
            st("U-1", RolledBack, 2),
            st("U-1", Running, 3),
        ];
        assert_eq!(rework_share(&ev), MetricValue::Share { part: 1, whole: 1 });
    }

    #[test]
    fn a_unit_that_only_waited_is_not_in_the_whole() {
        use UnitStatus::{Running, WaitsSlot};
        let ev = [st("U-1", WaitsSlot, 0), st("U-2", Running, 1)];
        assert_eq!(rework_share(&ev), MetricValue::Share { part: 0, whole: 1 });
        assert_eq!(rework_share(&ev[..1]), MetricValue::NoData);
    }

    #[test]
    fn an_outcome_on_another_kind_is_not_an_attempt() {
        let mut other = run("U-1", RunOutcome::Green);
        other.kind = "note".to_string();
        let ev = [run("U-1", RunOutcome::Red), other];
        assert_eq!(attempts_per_unit(&ev).get(&k("U-1")), Some(&1));
    }

    #[test]
    fn same_unit_id_in_two_projects_does_not_mix() {
        use UnitStatus::{AtGate, Running, WaitsSlot};
        let other = |mut e: EventView| {
            e.project = "q".to_string();
            e
        };
        let ev = [
            st("U-1", WaitsSlot, 0),
            other(st("U-1", Running, 5)),
            st("U-1", Running, 10),
            other(st("U-1", AtGate, 11)),
            other(st("U-1", Running, 12)),
            run("U-1", RunOutcome::Red),
            other(run("U-1", RunOutcome::Green)),
            other(run("U-1", RunOutcome::Red)),
        ];
        let q = ("q".to_string(), "U-1".to_string());
        let wait = waiting_per_unit(&ev, 100);
        assert_eq!((wait.get(&k("U-1")), wait.get(&q)), (Some(&10), None));
        let tries = attempts_per_unit(&ev);
        assert_eq!((tries.get(&k("U-1")), tries.get(&q)), (Some(&1), Some(&2)));
        assert_eq!(rework_share(&ev), MetricValue::Share { part: 1, whole: 2 });
    }

    #[test]
    fn empty_input_gives_empty_map_and_no_data() {
        assert!(attempts_per_unit(&[]).is_empty());
        assert_eq!(rework_share(&[]), MetricValue::NoData);
    }

    #[test]
    fn view_reads_status_unit_and_kind_from_a_journal() {
        let dir = TmpDir::new("waiting");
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
        let other: Event = serde_json::from_value(serde_json::json!({
            "seq": 3, "kind": "note", "project": "kapel",
            "who": {"role": "program"}, "unit": "U-1",
            "data": { "status": "done" },
        }))
        .unwrap();
        journal.append(other).unwrap();
        let recorded = read_all(&path).unwrap().events;
        let views: Vec<EventView> = recorded.iter().map(EventView::from).collect();
        assert_eq!(views.len(), 3);
        assert_eq!(views[2].status, None);
        for (v, r) in views.iter().zip(&recorded) {
            assert_eq!(v.at_ms, r.at_ms());
        }
        assert_eq!(views[0].status, Some(UnitStatus::WaitsSlot));
        assert_eq!(views[1].status, Some(UnitStatus::Running));
        assert!(
            views
                .iter()
                .take(2)
                .all(|v| v.unit.as_deref() == Some("U-1") && v.kind == STATUS)
        );
    }

    #[test]
    fn view_reads_main_state_from_a_journal() {
        let dir = TmpDir::new("mainstate");
        let path = dir.join("j.jsonl");
        use MainState::{Green, Red, Unknown};
        let mut journal = Journal::open(&path).unwrap();
        for (seq, kind, state) in [
            (1, "main_state", "green"),
            (2, "main_state", "red"),
            (3, "main_state", "unknown"),
            (4, "note", "green"),
            (5, "snapshot_red", "green"),
            (6, "snapshot_green", "red"),
        ] {
            let event: Event = serde_json::from_value(serde_json::json!({
                "seq": seq, "kind": kind, "project": "kapel",
                "who": {"role": "program"}, "data": { "state": state },
            }))
            .unwrap();
            journal.append(event).unwrap();
        }
        let recorded = read_all(&path).unwrap().events;
        let views: Vec<EventView> = recorded.iter().map(EventView::from).collect();
        let states: Vec<_> = views.iter().map(|v| v.main_state).collect();
        let want = [Some(Green), Some(Red), Some(Unknown), None, Some(Red), Some(Green)];
        assert_eq!(states, want);
        let now = views[3].at_ms + 1;
        assert_eq!(crate::green_share(&views[..4], now), MetricValue::NotChecked);
    }

    #[test]
    fn view_reads_release_events_from_a_journal() {
        let dir = TmpDir::new("release");
        let path = dir.join("j.jsonl");
        let mut journal = Journal::open(&path).unwrap();
        for (seq, kind) in [(1, "version_released"), (2, "version_restored"), (3, "release")] {
            let event: Event = serde_json::from_value(serde_json::json!({
                "seq": seq, "kind": kind, "project": "kapel",
                "who": {"role": "program"}, "data": { "result": "failed" },
            }))
            .unwrap();
            journal.append(event).unwrap();
        }
        let recorded = read_all(&path).unwrap().events;
        let views: Vec<EventView> = recorded.iter().map(EventView::from).collect();
        let got: Vec<_> = views.iter().map(|v| v.release_failed).collect();
        assert_eq!(got, [Some(false), Some(true), None]);
    }

    #[test]
    fn view_reads_plan_and_role_from_a_journal() {
        let dir = TmpDir::new("plan");
        let path = dir.join("j.jsonl");
        let mut journal = Journal::open(&path).unwrap();
        for (seq, kind, role) in [(1, "plan_change", "executor"), (2, "note", "owner")] {
            let event: Event = serde_json::from_value(serde_json::json!({
                "seq": seq, "kind": kind, "project": "kapel",
                "who": {"role": role}, "data": { "change": "added", "parent": "P-1" },
            }))
            .unwrap();
            journal.append(event).unwrap();
        }
        let recorded = read_all(&path).unwrap().events;
        let views: Vec<EventView> = recorded.iter().map(EventView::from).collect();
        assert_eq!(views[0].plan, Some(PlanChange::Added { has_parent: true }));
        assert_eq!(views[0].role, Some(Role::Executor));
        assert_eq!(views[1].plan, None);
        assert_eq!(views[1].role, Some(Role::Owner));
    }
}
