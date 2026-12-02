//! Device pool: states and the in-memory registry of devices (R-060, R-062).

use crate::card::{DeviceCard, DeviceId};
use crate::confirm::{Mismatch, Verdict};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoolState {
    InPool,
    Checking,
    Vanished,
    Retired,
}

impl PoolState {
    pub fn label(self) -> &'static str {
        match self {
            PoolState::InPool => "in_pool",
            PoolState::Checking => "checking",
            PoolState::Vanished => "vanished",
            PoolState::Retired => "retired",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PoolError {
    AlreadyKnown(String),
    UnknownDevice(String),
    IllegalTransition { id: String, from: PoolState },
}

pub(crate) struct Entry {
    card: DeviceCard,
    pub(crate) state: PoolState,
    pub(crate) last_seen: u64,
    rejection: Vec<Mismatch>,
}

/// Time is passed in by the caller as plain seconds; the registry never reads a clock.
#[derive(Default)]
pub struct Pool {
    pub(crate) entries: BTreeMap<String, Entry>,
}

impl Pool {
    pub fn new() -> Pool {
        Pool::default()
    }

    /// R-062: a new device is not in the pool before the check.
    pub fn add(&mut self, card: DeviceCard, now: u64) -> Result<(), PoolError> {
        let id = card.id.as_str().to_string();
        if self.entries.contains_key(&id) {
            return Err(PoolError::AlreadyKnown(id));
        }
        let entry = Entry {
            card,
            state: PoolState::Checking,
            last_seen: now,
            rejection: Vec::new(),
        };
        self.entries.insert(id, entry);
        Ok(())
    }

    fn entry_mut(&mut self, id: &DeviceId) -> Result<&mut Entry, PoolError> {
        self.entries
            .get_mut(id.as_str())
            .ok_or_else(|| PoolError::UnknownDevice(id.as_str().to_string()))
    }

    fn illegal(id: &DeviceId, from: PoolState) -> PoolError {
        PoolError::IllegalTransition {
            id: id.as_str().to_string(),
            from,
        }
    }

    /// R-062: a checking device moves to the pool when confirmed, or stays checking with its reasons.
    pub fn apply_check(&mut self, id: &DeviceId, verdict: Verdict) -> Result<(), PoolError> {
        let entry = self.entry_mut(id)?;
        if entry.state != PoolState::Checking {
            return Err(Pool::illegal(id, entry.state));
        }
        match verdict {
            Verdict::Confirmed => {
                entry.state = PoolState::InPool;
                entry.rejection.clear();
            }
            Verdict::Rejected(reasons) => entry.rejection = reasons,
        }
        Ok(())
    }

    /// R-062: a device in the pool goes back to checking.
    pub fn recheck(&mut self, id: &DeviceId) -> Result<(), PoolError> {
        let entry = self.entry_mut(id)?;
        if entry.state != PoolState::InPool {
            return Err(Pool::illegal(id, entry.state));
        }
        entry.state = PoolState::Checking;
        Ok(())
    }

    /// R-062: any device that is not retired moves to retired; only `reconnect` leaves it. The entry
    /// stays as history, so its id cannot be added again.
    pub fn retire(&mut self, id: &DeviceId) -> Result<(), PoolError> {
        let entry = self.entry_mut(id)?;
        if entry.state == PoolState::Retired {
            return Err(Pool::illegal(id, entry.state));
        }
        entry.state = PoolState::Retired;
        Ok(())
    }

    /// R-137: takes a retired device back with a new card; it must pass the check again (R-062).
    pub fn reconnect(&mut self, card: DeviceCard, now: u64) -> Result<(), PoolError> {
        let entry = self.entry_mut(&card.id)?;
        if entry.state != PoolState::Retired {
            return Err(Pool::illegal(&card.id, entry.state));
        }
        *entry = Entry {
            card,
            state: PoolState::Checking,
            last_seen: now,
            rejection: Vec::new(),
        };
        Ok(())
    }

    /// R-062: records the last sign of life of a device that is not retired.
    pub fn touch(&mut self, id: &DeviceId, now: u64) -> Result<(), PoolError> {
        let entry = self.entry_mut(id)?;
        if entry.state == PoolState::Retired {
            return Err(Pool::illegal(id, entry.state));
        }
        entry.last_seen = now;
        Ok(())
    }

    /// R-062, R-063: sets state and last-seen time from recorded facts; for rebuilding from the
    /// journal, not for live moves. A retired device is refused, since only `reconnect` leaves that
    /// state; a rejection list is cleared only when the state is in the pool.
    pub fn restore(&mut self, id: &DeviceId, state: PoolState, last_seen: u64) -> Result<(), PoolError> {
        let entry = self.entry_mut(id)?;
        if entry.state == PoolState::Retired {
            return Err(Pool::illegal(id, entry.state));
        }
        entry.state = state;
        entry.last_seen = last_seen;
        if state == PoolState::InPool {
            entry.rejection.clear();
        }
        Ok(())
    }

    /// R-062: the reasons of the last rejected check; empty when the last check was confirmed.
    pub fn last_rejection(&self, id: &DeviceId) -> Option<&[Mismatch]> {
        self.entries.get(id.as_str()).map(|e| e.rejection.as_slice())
    }

    pub fn state(&self, id: &DeviceId) -> Option<PoolState> {
        self.entries.get(id.as_str()).map(|e| e.state)
    }

    pub fn last_seen(&self, id: &DeviceId) -> Option<u64> {
        self.entries.get(id.as_str()).map(|e| e.last_seen)
    }

    pub fn card(&self, id: &DeviceId) -> Option<&DeviceCard> {
        self.entries.get(id.as_str()).map(|e| &e.card)
    }

    /// Every device id of the pool, whatever its state.
    pub fn all_ids(&self) -> Vec<&str> {
        self.entries.keys().map(String::as_str).collect()
    }

    pub fn in_pool_ids(&self) -> Vec<&str> {
        let in_pool = self.entries.iter().filter(|(_, e)| e.state == PoolState::InPool);
        in_pool.map(|(id, _)| id.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::parse_devices;

    fn card(id: &str, project: &str) -> DeviceCard {
        let text = format!(
            "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\n\
             env_version = \"0.1\"\nprojects = [\"{project}\"]\nkind = \"own\"\n\
             [device.processor]\ncores = 2\nmodel = \"cpu-x\"\n[device.programs]\n"
        );
        parse_devices(&text).unwrap().remove(0)
    }

    fn id(s: &str) -> DeviceId {
        DeviceId::new(s).unwrap()
    }

    fn pooled(pool: &mut Pool, name: &str) {
        pool.add(card(name, "p"), 1).unwrap();
        pool.apply_check(&id(name), Verdict::Confirmed).unwrap();
    }

    #[test]
    fn new_device_is_checking_and_not_listed() {
        let mut pool = Pool::new();
        pool.add(card("dev-a", "p"), 7).unwrap();
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::Checking));
        assert!(pool.in_pool_ids().is_empty());
        assert_eq!(pool.last_seen(&id("dev-a")), Some(7));
        assert_eq!(pool.state(&id("dev-z")), None);
    }

    #[test]
    fn duplicate_id_is_an_error() {
        let mut pool = Pool::new();
        pool.add(card("dev-a", "p"), 1).unwrap();
        assert_eq!(
            pool.add(card("dev-a", "q"), 2),
            Err(PoolError::AlreadyKnown("dev-a".into()))
        );
        assert_eq!(pool.last_seen(&id("dev-a")), Some(1));
    }

    #[test]
    fn two_projects_and_three_devices_share_one_registry() {
        let mut pool = Pool::new();
        for (name, project) in [("dev-c", "proj-a"), ("dev-a", "proj-b"), ("dev-b", "proj-a")] {
            pool.add(card(name, project), 1).unwrap();
        }
        let projects = |n: &str| pool.card(&id(n)).map(|c| c.projects.clone());
        assert_eq!(projects("dev-a"), Some(vec!["proj-b".to_string()]));
        assert_eq!(projects("dev-c"), Some(vec!["proj-a".to_string()]));
        assert_eq!(projects("dev-b"), Some(vec!["proj-a".to_string()]));
        assert!(pool.in_pool_ids().is_empty());
    }

    #[test]
    fn state_names_are_snake_case_and_unknown_is_rejected() {
        let all = [
            PoolState::InPool,
            PoolState::Checking,
            PoolState::Vanished,
            PoolState::Retired,
        ];
        for state in all {
            let json = serde_json::to_string(&state).unwrap();
            assert_eq!(json, format!("\"{}\"", state.label()));
            assert_eq!(serde_json::from_str::<PoolState>(&json).unwrap(), state);
        }
        assert!(serde_json::from_str::<PoolState>("\"gone\"").is_err());
    }

    #[test]
    fn confirmed_check_enters_the_pool() {
        let mut pool = Pool::new();
        pool.add(card("dev-a", "p"), 1).unwrap();
        assert_eq!(pool.apply_check(&id("dev-a"), Verdict::Confirmed), Ok(()));
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::InPool));
        assert_eq!(pool.in_pool_ids(), vec!["dev-a"]);
        assert!(pool.last_rejection(&id("dev-a")).is_some_and(|r| r.is_empty()));
    }

    #[test]
    fn rejected_check_keeps_reasons_and_stays_out() {
        let mut pool = Pool::new();
        pool.add(card("dev-a", "p"), 1).unwrap();
        let rejected = Verdict::Rejected(vec![Mismatch::MemoryOverstated]);
        assert_eq!(pool.apply_check(&id("dev-a"), rejected), Ok(()));
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::Checking));
        assert!(pool.in_pool_ids().is_empty());
        assert_eq!(
            pool.last_rejection(&id("dev-a")),
            Some(&[Mismatch::MemoryOverstated][..])
        );
        let rejected = Verdict::Rejected(vec![Mismatch::ClaudeMissing]);
        assert_eq!(pool.apply_check(&id("dev-a"), rejected), Ok(()));
        assert_eq!(pool.last_rejection(&id("dev-a")), Some(&[Mismatch::ClaudeMissing][..]));
        assert_eq!(pool.apply_check(&id("dev-a"), Verdict::Confirmed), Ok(()));
        assert!(pool.last_rejection(&id("dev-a")).is_some_and(|r| r.is_empty()));
    }

    #[test]
    fn recheck_moves_back_to_checking() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-a");
        assert_eq!(pool.recheck(&id("dev-a")), Ok(()));
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::Checking));
        assert!(pool.in_pool_ids().is_empty());
        assert_eq!(
            pool.recheck(&id("dev-a")),
            Err(PoolError::IllegalTransition {
                id: "dev-a".into(),
                from: PoolState::Checking
            })
        );
    }

    #[test]
    fn apply_check_on_in_pool_device_changes_nothing() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-a");
        let rejected = Verdict::Rejected(vec![Mismatch::ClaudeMissing]);
        assert_eq!(
            pool.apply_check(&id("dev-a"), rejected),
            Err(PoolError::IllegalTransition {
                id: "dev-a".into(),
                from: PoolState::InPool
            })
        );
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::InPool));
        assert!(pool.last_rejection(&id("dev-a")).is_some_and(|r| r.is_empty()));
        assert_eq!(pool.last_seen(&id("dev-a")), Some(1));
        assert_eq!(pool.in_pool_ids(), vec!["dev-a"]);
    }

    #[test]
    fn unknown_id_is_a_typed_error() {
        let mut pool = Pool::new();
        let unknown = || PoolError::UnknownDevice("dev-z".into());
        assert_eq!(pool.apply_check(&id("dev-z"), Verdict::Confirmed), Err(unknown()));
        assert_eq!(pool.recheck(&id("dev-z")), Err(unknown()));
        assert_eq!(pool.last_rejection(&id("dev-z")), None);
    }

    #[test]
    fn restore_sets_state_and_last_seen() {
        let mut pool = Pool::new();
        pool.add(card("dev-a", "p"), 1).unwrap();
        let rejected = Verdict::Rejected(vec![Mismatch::ClaudeMissing]);
        pool.apply_check(&id("dev-a"), rejected).unwrap();
        assert_eq!(pool.restore(&id("dev-a"), PoolState::Vanished, 50), Ok(()));
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::Vanished));
        assert_eq!(pool.last_seen(&id("dev-a")), Some(50));
        assert_eq!(pool.last_rejection(&id("dev-a")), Some(&[Mismatch::ClaudeMissing][..]));
        assert_eq!(pool.restore(&id("dev-a"), PoolState::InPool, 60), Ok(()));
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::InPool));
        assert_eq!(pool.last_seen(&id("dev-a")), Some(60));
        assert!(pool.last_rejection(&id("dev-a")).is_some_and(|r| r.is_empty()));
    }

    #[test]
    fn restore_unknown_and_retired_are_errors() {
        let mut pool = Pool::new();
        assert_eq!(
            pool.restore(&id("dev-z"), PoolState::InPool, 1),
            Err(PoolError::UnknownDevice("dev-z".into()))
        );
        pooled(&mut pool, "dev-a");
        pool.retire(&id("dev-a")).unwrap();
        assert_eq!(
            pool.restore(&id("dev-a"), PoolState::InPool, 9),
            Err(PoolError::IllegalTransition {
                id: "dev-a".into(),
                from: PoolState::Retired
            })
        );
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::Retired));
    }

    #[test]
    fn retired_refuses_every_move_and_cannot_be_re_added() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-a");
        assert_eq!(pool.retire(&id("dev-a")), Ok(()));
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::Retired));
        assert!(pool.in_pool_ids().is_empty());
        let retired = || PoolError::IllegalTransition {
            id: "dev-a".into(),
            from: PoolState::Retired,
        };
        assert_eq!(pool.retire(&id("dev-a")), Err(retired()));
        assert_eq!(pool.recheck(&id("dev-a")), Err(retired()));
        assert_eq!(pool.apply_check(&id("dev-a"), Verdict::Confirmed), Err(retired()));
        assert_eq!(
            pool.add(card("dev-a", "q"), 9),
            Err(PoolError::AlreadyKnown("dev-a".into()))
        );
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::Retired));
        assert_eq!(pool.last_seen(&id("dev-a")), Some(1));
        assert_eq!(pool.retire(&id("dev-z")), Err(PoolError::UnknownDevice("dev-z".into())));
    }

    #[test]
    fn reconnected_device_is_checking_with_the_new_card_and_no_old_reasons() {
        let mut pool = Pool::new();
        pool.add(card("dev-a", "p"), 1).unwrap();
        let rejected = Verdict::Rejected(vec![Mismatch::ClaudeMissing]);
        pool.apply_check(&id("dev-a"), rejected).unwrap();
        pool.retire(&id("dev-a")).unwrap();
        assert_eq!(pool.reconnect(card("dev-a", "q"), 20), Ok(()));
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::Checking));
        assert_eq!(pool.last_seen(&id("dev-a")), Some(20));
        assert_eq!(pool.card(&id("dev-a")), Some(&card("dev-a", "q")));
        assert!(pool.last_rejection(&id("dev-a")).is_some_and(|r| r.is_empty()));
        assert!(pool.in_pool_ids().is_empty());
        assert_eq!(pool.apply_check(&id("dev-a"), Verdict::Confirmed), Ok(()));
        assert_eq!(pool.in_pool_ids(), vec!["dev-a"]);
    }

    #[test]
    fn reconnect_of_unknown_or_not_retired_device_changes_nothing() {
        let mut pool = Pool::new();
        assert_eq!(
            pool.reconnect(card("dev-z", "q"), 9),
            Err(PoolError::UnknownDevice("dev-z".into()))
        );
        assert_eq!(pool.state(&id("dev-z")), None);
        pool.add(card("dev-a", "p"), 1).unwrap();
        let rejected = Verdict::Rejected(vec![Mismatch::ClaudeMissing]);
        pool.apply_check(&id("dev-a"), rejected).unwrap();
        pooled(&mut pool, "dev-b");
        pooled(&mut pool, "dev-c");
        pool.restore(&id("dev-c"), PoolState::Vanished, 1).unwrap();
        for (name, from) in [
            ("dev-a", PoolState::Checking),
            ("dev-b", PoolState::InPool),
            ("dev-c", PoolState::Vanished),
        ] {
            assert_eq!(
                pool.reconnect(card(name, "q"), 9),
                Err(PoolError::IllegalTransition { id: name.into(), from })
            );
            assert_eq!(pool.state(&id(name)), Some(from));
            assert_eq!(pool.last_seen(&id(name)), Some(1));
            assert_eq!(pool.card(&id(name)), Some(&card(name, "p")));
        }
        assert_eq!(pool.last_rejection(&id("dev-a")), Some(&[Mismatch::ClaudeMissing][..]));
    }

    #[test]
    fn touch_updates_last_seen() {
        let mut pool = Pool::new();
        pool.add(card("dev-a", "p"), 1).unwrap();
        assert_eq!(pool.touch(&id("dev-a"), 50), Ok(()));
        assert_eq!(pool.last_seen(&id("dev-a")), Some(50));
        assert_eq!(pool.state(&id("dev-a")), Some(PoolState::Checking));
        pool.retire(&id("dev-a")).unwrap();
        assert_eq!(
            pool.touch(&id("dev-a"), 99),
            Err(PoolError::IllegalTransition {
                id: "dev-a".into(),
                from: PoolState::Retired
            })
        );
        assert_eq!(pool.last_seen(&id("dev-a")), Some(50));
        assert_eq!(
            pool.touch(&id("dev-z"), 5),
            Err(PoolError::UnknownDevice("dev-z".into()))
        );
    }

    #[test]
    fn in_pool_ids_are_sorted_by_id() {
        let mut pool = Pool::new();
        for name in ["dev-c", "dev-a", "dev-b"] {
            pooled(&mut pool, name);
        }
        assert_eq!(pool.in_pool_ids(), vec!["dev-a", "dev-b", "dev-c"]);
        assert_eq!(pool.retire(&id("dev-b")), Ok(()));
        assert_eq!(pool.in_pool_ids(), vec!["dev-a", "dev-c"]);
    }
}
