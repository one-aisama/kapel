//! The vanished device rule: heartbeat and sweep over the pool (R-063).

use crate::card::DeviceId;
use crate::pool::{Pool, PoolError, PoolState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vanished {
    pub id: String,
    pub silent_for_secs: u64,
    pub reason: String,
}

/// R-062, R-063: a sign of life. A vanished device goes to checking, never straight to the pool.
pub fn heartbeat(pool: &mut Pool, id: &DeviceId, now: u64) -> Result<(), PoolError> {
    let entry = pool
        .entries
        .get_mut(id.as_str())
        .ok_or_else(|| PoolError::UnknownDevice(id.as_str().to_string()))?;
    match entry.state {
        PoolState::Retired => Err(PoolError::IllegalTransition {
            id: id.as_str().to_string(),
            from: PoolState::Retired,
        }),
        PoolState::Vanished => {
            entry.state = PoolState::Checking;
            entry.last_seen = now;
            Ok(())
        }
        PoolState::InPool | PoolState::Checking => {
            entry.last_seen = now;
            Ok(())
        }
    }
}

/// R-063: a device silent for strictly longer than the threshold vanishes. The caller writes the journal record.
pub fn sweep(pool: &mut Pool, now: u64, threshold_secs: u64) -> Vec<Vanished> {
    let mut vanished = Vec::new();
    for (id, entry) in pool.entries.iter_mut() {
        if !matches!(entry.state, PoolState::InPool | PoolState::Checking) {
            continue;
        }
        let silent_for_secs = now.saturating_sub(entry.last_seen);
        if silent_for_secs <= threshold_secs {
            continue;
        }
        entry.state = PoolState::Vanished;
        vanished.push(Vanished {
            id: id.clone(),
            silent_for_secs,
            reason: format!("no sign of life for {silent_for_secs}s, threshold {threshold_secs}s"),
        });
    }
    vanished
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{DeviceCard, parse_devices};
    use crate::confirm::Verdict;

    fn card(id: &str) -> DeviceCard {
        parse_devices(&format!("[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\nenv_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n[device.processor]\ncores = 2\nmodel = \"cpu-x\"\n[device.programs]\n")).unwrap().remove(0)
    }

    fn did(s: &str) -> DeviceId {
        DeviceId::new(s).unwrap()
    }

    fn pooled(pool: &mut Pool, name: &str, now: u64) {
        pool.add(card(name), now).unwrap();
        pool.apply_check(&did(name), Verdict::Confirmed).unwrap();
    }

    #[test]
    fn silent_past_threshold_vanishes() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-a", 100);
        let expected = vec![Vanished {
            id: "dev-a".into(),
            silent_for_secs: 11,
            reason: "no sign of life for 11s, threshold 10s".into(),
        }];
        assert_eq!(sweep(&mut pool, 111, 10), expected);
        assert_eq!(pool.state(&did("dev-a")), Some(PoolState::Vanished));
    }

    #[test]
    fn at_threshold_does_not_vanish() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-a", 100);
        assert!(sweep(&mut pool, 110, 10).is_empty());
        assert_eq!(pool.state(&did("dev-a")), Some(PoolState::InPool));
    }

    #[test]
    fn vanished_is_not_in_pool_ids() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-a", 100);
        pooled(&mut pool, "dev-b", 100);
        pool.add(card("dev-c"), 100).unwrap();
        heartbeat(&mut pool, &did("dev-b"), 120).unwrap();
        sweep(&mut pool, 125, 10);
        assert_eq!(pool.in_pool_ids(), vec!["dev-b"]);
        assert_eq!(pool.state(&did("dev-c")), Some(PoolState::Vanished));
    }

    #[test]
    fn heartbeat_returns_vanished_to_checking() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-a", 100);
        sweep(&mut pool, 200, 10);
        assert_eq!(heartbeat(&mut pool, &did("dev-a"), 210), Ok(()));
        assert_eq!(pool.state(&did("dev-a")), Some(PoolState::Checking));
        assert_eq!(pool.last_seen(&did("dev-a")), Some(210));
        assert!(pool.in_pool_ids().is_empty());
        assert_eq!(
            heartbeat(&mut pool, &did("dev-z"), 210),
            Err(PoolError::UnknownDevice("dev-z".into()))
        );
    }

    #[test]
    fn retired_is_never_touched() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-a", 100);
        pool.retire(&did("dev-a")).unwrap();
        assert!(sweep(&mut pool, 1000, 10).is_empty());
        assert_eq!(pool.state(&did("dev-a")), Some(PoolState::Retired));
        assert_eq!(
            heartbeat(&mut pool, &did("dev-a"), 1001),
            Err(PoolError::IllegalTransition {
                id: "dev-a".into(),
                from: PoolState::Retired
            })
        );
        assert_eq!(pool.last_seen(&did("dev-a")), Some(100));
    }

    #[test]
    fn two_devices_vanish_in_id_order() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-c", 100);
        pooled(&mut pool, "dev-a", 100);
        let ids: Vec<String> = sweep(&mut pool, 200, 10).into_iter().map(|v| v.id).collect();
        assert_eq!(ids, vec!["dev-a", "dev-c"]);
    }
}
