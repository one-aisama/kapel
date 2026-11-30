//! Device pool: states and the in-memory registry of devices (R-060, R-062).

use crate::card::{DeviceCard, DeviceId};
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
}

struct Entry {
    card: DeviceCard,
    state: PoolState,
    last_seen: u64,
}

/// Time is passed in by the caller as plain seconds; the registry never reads a clock.
#[derive(Default)]
pub struct Pool {
    entries: BTreeMap<String, Entry>,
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
        };
        self.entries.insert(id, entry);
        Ok(())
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
}
