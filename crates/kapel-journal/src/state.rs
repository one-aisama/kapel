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
}

fn status_of(rec: &Recorded) -> Option<UnitStatus> {
    let e = rec.event();
    let raw = e.data.as_ref()?.get("status")?.clone();
    (e.kind == STATUS_KIND).then(|| serde_json::from_value(raw).ok())?
}

impl State {
    /// Folds events in order: last status wins, last event with the unit sets the move time.
    pub fn from_events(events: &[Recorded]) -> Self {
        let mut units = BTreeMap::new();
        for rec in events {
            let Some(id) = rec.event().unit.as_ref() else { continue };
            let st = units.entry(id.clone()).or_insert(UnitState {
                status: None,
                last_move_ms: 0,
            });
            st.last_move_ms = rec.at_ms();
            if let Some(s) = status_of(rec) {
                st.status = Some(s);
            }
        }
        Self { units }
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

    fn file(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bm-state-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("j.jsonl")
    }

    fn write(path: &Path, events: Vec<Event>) {
        let mut j = Journal::open(path).unwrap();
        for e in events {
            j.append(e).unwrap();
        }
    }

    #[test]
    fn statuses_change_in_order() {
        let p = file("order");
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
    fn same_file_read_twice_gives_equal_state() {
        let p = file("twice");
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
