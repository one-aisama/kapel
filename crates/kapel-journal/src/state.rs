//! Unit state from the journal: status and time of the last move (R-099, R-101).

use crate::event::Recorded;
use crate::read::{ReadError, read_all};
use kapel_model::UnitStatus;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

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
    /// States keyed by (project of the event, unit id).
    by_project: BTreeMap<(String, String), UnitState>,
}

/// The folded state with the events it covers: their number and clones of sampled events of them.
struct Cached {
    state: Arc<State>,
    len: usize,
    addr: usize,
    epoch: u64,
    samples: Vec<(usize, Recorded)>,
}

/// Positions checked in a fold of `len` events: all up to 4096, else the first 64, the last 64
/// and every 997th.
fn sampled(events: &[Recorded]) -> Vec<(usize, Recorded)> {
    let len = events.len();
    let positions: Vec<usize> = if len <= 4096 {
        (0..len).collect()
    } else {
        (0..64).chain(len - 64..len).chain((0..len).step_by(997)).collect()
    };
    positions.into_iter().map(|at| (at, events[at].clone())).collect()
}

fn same_prefix(cached: &Cached, events: &[Recorded]) -> bool {
    cached.addr == events.as_ptr() as usize
        && cached.epoch == crate::epoch::epoch()
        && cached.samples.iter().all(|(at, rec)| events.get(*at) == Some(rec))
}

/// How many folds are kept: one per slice that is live at the same time.
const KEPT: usize = 4;

/// The kept folds, the least recently used first.
static CACHE: Mutex<Vec<Cached>> = Mutex::new(Vec::new());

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
        state.extend(events);
        state
    }

    fn extend(&mut self, events: &[Recorded]) {
        for rec in events {
            let Some(id) = rec.event().unit.as_ref() else { continue };
            apply(&mut self.by_project, (rec.event().project.clone(), id.clone()), rec);
        }
    }

    /// Same as `from_events`, but the folds of the last `KEPT` slices are kept process-wide: a
    /// slice that goes on from a kept one (every sampled event of the kept fold equals the event of
    /// the slice at its position, at the same buffer address and in the same journal epoch) folds
    /// only the new events; any other slice is folded whole, in place of the least recently used.
    pub fn shared(events: &[Recorded]) -> Arc<State> {
        if events.is_empty() {
            return Arc::new(Self::default());
        }
        let epoch = crate::epoch::epoch();
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let kept = cache
            .iter()
            .enumerate()
            .filter(|(_, c)| c.len <= events.len() && same_prefix(c, events))
            .max_by_key(|(_, c)| c.len)
            .map(|(at, _)| at);
        let state = match kept.map(|at| cache.remove(at)) {
            Some(c) if c.len == events.len() => {
                let state = c.state.clone();
                cache.push(c);
                return state;
            }
            Some(c) => {
                let mut state = c.state;
                Arc::make_mut(&mut state).extend(&events[c.len..]);
                state
            }
            None => Arc::new(Self::from_events(events)),
        };
        if cache.len() == KEPT {
            cache.remove(0);
        }
        cache.push(Cached {
            state: state.clone(),
            len: events.len(),
            addr: events.as_ptr() as usize,
            epoch,
            samples: sampled(events),
        });
        state
    }

    /// Reads the journal file and folds it.
    pub fn from_file(path: &Path) -> Result<Self, ReadError> {
        Ok(Self::from_events(&read_all(path)?.events))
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

    /// Held by every test of `shared`: the kept folds and the epoch are process-wide.
    static SHARED: Mutex<()> = Mutex::new(());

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
        assert_eq!(s.status_in("kapel", "U-1"), Some(UnitStatus::Merged));
        assert_eq!(s.status_in("kapel", "U-2"), Some(UnitStatus::InList));
        assert_eq!(s.status_in("kapel", "U-3"), None);
    }

    #[test]
    fn last_move_is_last_event_of_the_unit() {
        let events = vec![
            Recorded::stamp(ev(1, STATUS_KIND, Some("U-1"), Some("running")), 10),
            Recorded::stamp(ev(2, "gate_red", Some("U-1"), Some("stuck")), 20),
            Recorded::stamp(ev(3, "note", None, None), 30),
        ];
        let s = State::from_events(&events);
        assert_eq!(s.last_move_ms_in("kapel", "U-1"), Some(20));
        assert_eq!(s.status_in("kapel", "U-1"), Some(UnitStatus::Running));
        assert_eq!(s.last_move_ms_in("kapel", "note"), None);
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

    #[test]
    fn shared_equals_from_events_when_the_journal_changes() {
        let _lock = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let at =
            |seq, unit: &str, status, at_ms| Recorded::stamp(ev(seq, STATUS_KIND, Some(unit), Some(status)), at_ms);
        let base = vec![
            at(1, "U-1", "running", 10),
            at(2, "U-2", "stuck", 20),
            at(3, "U-1", "at_gate", 30),
        ];
        let check = |events: &[Recorded]| assert_eq!(*State::shared(events), State::from_events(events));
        check(&base);
        let mut grown = base.clone();
        grown.push(at(4, "U-3", "in_list", 40));
        check(&grown);
        grown.push(at(5, "U-1", "merged", 50));
        grown.push(at(6, "U-2", "done", 60));
        check(&grown);
        check(&grown[..2]);
        let other = vec![at(1, "U-9", "running", 11), at(2, "U-8", "stuck", 21)];
        check(&other);
        let mut rolled = other[..1].to_vec();
        rolled.push(at(2, "U-7", "done", 22));
        check(&rolled);
        rolled.push(at(3, "U-9", "merged", 33));
        check(&rolled);
        let rewritten = [
            rolled[0].clone(),
            at(2, "U-5", "stuck", 23),
            at(3, "U-5", "merged", 34),
            at(4, "U-9", "done", 44),
        ];
        check(&rewritten);
        check(&[]);
    }

    #[test]
    fn shared_rejects_a_journal_with_a_different_middle() {
        let _lock = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let at =
            |seq, unit: &str, status, at_ms| Recorded::stamp(ev(seq, STATUS_KIND, Some(unit), Some(status)), at_ms);
        let check = |events: &[Recorded]| assert_eq!(*State::shared(events), State::from_events(events));
        let first = at(1, "U-1", "running", 10);
        let last = at(3, "U-1", "done", 30);
        let one = vec![first.clone(), at(2, "U-2", "stuck", 20), last.clone()];
        let two = vec![first.clone(), at(2, "U-3", "merged", 20), last.clone()];
        check(&one);
        check(&two);
        check(&one);
        let longer = vec![first, at(2, "U-4", "done", 20), last, at(4, "U-5", "running", 40)];
        check(&longer);
    }

    #[test]
    fn shared_keeps_two_live_journals_apart_and_folds_again_after_a_bump() {
        let _lock = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let at =
            |seq, unit: &str, status, at_ms| Recorded::stamp(ev(seq, STATUS_KIND, Some(unit), Some(status)), at_ms);
        let first = at(1, "U-1", "running", 10);
        let last = at(3, "U-1", "done", 30);
        let one = vec![first.clone(), at(2, "U-2", "stuck", 20), last.clone()];
        let two = vec![first, at(2, "U-3", "merged", 20), last];
        for events in [&one, &two, &one, &two] {
            assert_eq!(*State::shared(events), State::from_events(events));
        }
        let before = State::shared(&one);
        crate::epoch::bump();
        let after = State::shared(&one);
        assert!(!Arc::ptr_eq(&before, &after));
        assert_eq!(*after, State::from_events(&one));
    }

    #[test]
    fn shared_keeps_a_fold_per_live_slice_and_drops_the_least_recently_used() {
        let _lock = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let slices: Vec<Vec<Recorded>> = (1..=5)
            .map(|n| vec![Recorded::stamp(ev(n, STATUS_KIND, Some("U-1"), Some("running")), n)])
            .collect();
        let first = State::shared(&slices[0]);
        let second = State::shared(&slices[1]);
        assert!(Arc::ptr_eq(&first, &State::shared(&slices[0])));
        assert!(Arc::ptr_eq(&second, &State::shared(&slices[1])));
        State::shared(&slices[2]);
        State::shared(&slices[3]);
        assert!(Arc::ptr_eq(&first, &State::shared(&slices[0])));
        State::shared(&slices[4]);
        assert!(Arc::ptr_eq(&first, &State::shared(&slices[0])));
        assert!(!Arc::ptr_eq(&second, &State::shared(&slices[1])));
    }
}
