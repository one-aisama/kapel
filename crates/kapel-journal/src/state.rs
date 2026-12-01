//! Unit state from the journal: status and time of the last move (R-099, R-101).

use crate::event::Recorded;
use crate::read::{ReadError, read_all};
use kapel_model::UnitStatus;
use std::collections::BTreeMap;
use std::path::Path;

/// Event kind that carries a status change; the status is `data.status` (snake_case, R-040).
pub const STATUS_KIND: &str = "status";

/// State of one unit as the journal tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitState {
    /// Status from the last status event; `None` while the unit has only other events.
    pub status: Option<UnitStatus>,
    /// Journal time (ms) of the last event that names this unit.
    pub last_move_ms: u64,
}

/// State of all units; equal journals give equal states.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    units: BTreeMap<String, UnitState>,
    /// The same states keyed by (project of the event, unit id).
    by_project: BTreeMap<(String, String), UnitState>,
}

fn status_of(rec: &Recorded) -> Option<UnitStatus> {
    let e = rec.event();
    let raw = e.data.as_ref()?.get("status")?.clone();
    (e.kind == STATUS_KIND).then(|| serde_json::from_value(raw).ok())?
}

/// Applies one event of a unit: last status wins, the event time is the move time.
fn apply<K: Ord>(units: &mut BTreeMap<K, UnitState>, key: K, rec: &Recorded) {
    let st = units.entry(key).or_insert(UnitState {
        status: None,
        last_move_ms: 0,
    });
    st.last_move_ms = rec.at_ms();
    if let Some(s) = status_of(rec) {
        st.status = Some(s);
    }
}

impl State {
    /// Folds events in order: last status wins, last event with the unit sets the move time.
    pub fn from_events(events: &[Recorded]) -> Self {
        let mut state = Self::default();
        for rec in events {
            let Some(id) = rec.event().unit.as_ref() else { continue };
            apply(&mut state.units, id.clone(), rec);
            apply(&mut state.by_project, (rec.event().project.clone(), id.clone()), rec);
        }
        state
    }

    /// Reads the journal file and folds it.
    pub fn from_file(path: &Path) -> Result<Self, ReadError> {
        Ok(Self::from_events(&read_all(path)?.events))
    }

    pub fn unit(&self, id: &str) -> Option<&UnitState> {
        self.units.get(id)
    }

    pub fn status(&self, id: &str) -> Option<UnitStatus> {
        self.unit(id)?.status
    }

    pub fn last_move_ms(&self, id: &str) -> Option<u64> {
        Some(self.unit(id)?.last_move_ms)
    }

    pub fn unit_in(&self, project: &str, id: &str) -> Option<&UnitState> {
        self.by_project.get(&(project.to_owned(), id.to_owned()))
    }

    pub fn status_in(&self, project: &str, id: &str) -> Option<UnitStatus> {
        self.unit_in(project, id)?.status
    }

    pub fn last_move_ms_in(&self, project: &str, id: &str) -> Option<u64> {
        Some(self.unit_in(project, id)?.last_move_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::write::Journal;

    fn ev(seq: u64, kind: &str, unit: Option<&str>, status: Option<&str>) -> Event {
        let mut v = serde_json::json!({"seq": seq, "kind": kind, "project": "kapel", "who": {"role": "program"}});
        if let Some(u) = unit {
            v["unit"] = u.into();
        }
        if let Some(s) = status {
            v["data"] = serde_json::json!({"status": s});
        }
        serde_json::from_value(v).unwrap()
    }

    fn file(name: &str) -> (crate::testdir::TestDir, std::path::PathBuf) {
        let dir = crate::testdir::TestDir::new("state", name);
        let path = dir.join("j.jsonl");
        (dir, path)
    }

    fn write(path: &Path, events: Vec<Event>) {
        let mut j = Journal::open(path).unwrap();
        for e in events {
            j.append(e).unwrap();
        }
    }

    #[test]
    fn statuses_change_in_order() {
        let (_dir, p) = file("order");
        write(
            &p,
            vec![
                ev(1, STATUS_KIND, Some("U-1"), Some("running")),
                ev(2, STATUS_KIND, Some("U-2"), Some("in_list")),
                ev(3, STATUS_KIND, Some("U-1"), Some("at_gate")),
                ev(4, STATUS_KIND, Some("U-1"), Some("merged")),
            ],
        );
        let s = State::from_file(&p).unwrap();
        assert_eq!(s.status("U-1"), Some(UnitStatus::Merged));
        assert_eq!(s.status("U-2"), Some(UnitStatus::InList));
        assert_eq!(s.status("U-3"), None);
    }

    #[test]
    fn last_move_is_last_event_of_the_unit() {
        let events = vec![
            Recorded::stamp(ev(1, STATUS_KIND, Some("U-1"), Some("running")), 10),
            Recorded::stamp(ev(2, "gate_red", Some("U-1"), Some("stuck")), 20),
            Recorded::stamp(ev(3, "note", None, None), 30),
        ];
        let s = State::from_events(&events);
        assert_eq!(s.last_move_ms("U-1"), Some(20));
        assert_eq!(s.status("U-1"), Some(UnitStatus::Running));
        assert_eq!(s.last_move_ms("note"), None);
    }

    #[test]
    fn same_unit_id_is_kept_apart_by_project() {
        let at = |seq, project: &str, status, at_ms| {
            let mut e = ev(seq, STATUS_KIND, Some("U-1"), Some(status));
            e.project = project.into();
            Recorded::stamp(e, at_ms)
        };
        let s = State::from_events(&[at(1, "alpha", "running", 10), at(2, "beta", "stuck", 20)]);
        assert_eq!(s.status_in("alpha", "U-1"), Some(UnitStatus::Running));
        assert_eq!(s.status_in("beta", "U-1"), Some(UnitStatus::Stuck));
        assert_eq!(s.last_move_ms_in("alpha", "U-1"), Some(10));
        assert_eq!(s.last_move_ms_in("beta", "U-1"), Some(20));
        for (project, status, at_ms) in [("alpha", UnitStatus::Running, 10), ("beta", UnitStatus::Stuck, 20)] {
            let expected = UnitState {
                status: Some(status),
                last_move_ms: at_ms,
            };
            assert_eq!(s.unit_in(project, "U-1"), Some(&expected));
        }
        assert_eq!(s.unit_in("gamma", "U-1"), None);
        assert_eq!(s.status_in("gamma", "U-1"), None);
        assert_eq!(s.last_move_ms_in("gamma", "U-1"), None);
    }

    #[test]
    fn same_file_read_twice_gives_equal_state() {
        let (_dir, p) = file("twice");
        write(
            &p,
            vec![
                ev(1, STATUS_KIND, Some("U-1"), Some("done")),
                ev(2, STATUS_KIND, Some("U-2"), Some("stuck")),
            ],
        );
        assert_eq!(State::from_file(&p).unwrap(), State::from_file(&p).unwrap());
    }
}
