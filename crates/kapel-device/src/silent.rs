//! A withdrawn device that goes silent while its runs are going is reported lost (R-063, R-137).

use crate::card::DeviceId;
use crate::pool::{Pool, PoolError, PoolState};
use crate::vanish::Vanished;

/// R-137: the ids of the retired devices, sorted.
pub fn retired_ids(pool: &Pool) -> Vec<&str> {
    let retired = pool.entries.iter().filter(|(_, e)| e.state == PoolState::Retired);
    retired.map(|(id, _)| id.as_str()).collect()
}

/// R-063, R-137: a sign of life of a retired device; it stays retired.
pub fn heartbeat_withdrawn(pool: &mut Pool, id: &DeviceId, now: u64) -> Result<(), PoolError> {
    let entry = pool
        .entries
        .get_mut(id.as_str())
        .ok_or_else(|| PoolError::UnknownDevice(id.as_str().to_string()))?;
    if entry.state != PoolState::Retired {
        return Err(PoolError::IllegalTransition {
            id: id.as_str().to_string(),
            from: entry.state,
        });
    }
    entry.last_seen = now;
    Ok(())
}

/// R-063: the retired devices with going runs that were silent strictly longer than the threshold,
/// in id order. The pool does not change; the caller writes the journal record.
pub fn silent_withdrawn(pool: &Pool, with_going_runs: &[&str], now: u64, threshold_secs: u64) -> Vec<Vanished> {
    let mut silent = Vec::new();
    for (id, entry) in &pool.entries {
        if entry.state != PoolState::Retired || !with_going_runs.contains(&id.as_str()) {
            continue;
        }
        let silent_for_secs = now.saturating_sub(entry.last_seen);
        if silent_for_secs <= threshold_secs {
            continue;
        }
        silent.push(Vanished {
            id: id.clone(),
            silent_for_secs,
            reason: format!("no sign of life for {silent_for_secs}s, threshold {threshold_secs}s"),
        });
    }
    silent
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::parse_devices;
    use crate::confirm::Verdict;

    fn did(s: &str) -> DeviceId {
        DeviceId::new(s).unwrap()
    }

    fn pooled(pool: &mut Pool, id: &str) {
        let text = format!(
            "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\n\
             env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
             [device.processor]\ncores = 2\nmodel = \"cpu-x\"\n[device.programs]\n"
        );
        pool.add(parse_devices(&text).unwrap().remove(0), 100).unwrap();
        pool.apply_check(&did(id), Verdict::Confirmed).unwrap();
    }

    fn withdrawn(ids: &[&str]) -> Pool {
        let mut pool = Pool::new();
        for id in ids {
            pooled(&mut pool, id);
            pool.retire(&did(id)).unwrap();
        }
        pool
    }

    #[test]
    fn silent_retired_device_with_runs_is_reported_and_stays_retired() {
        let pool = withdrawn(&["dev-c", "dev-a"]);
        let lost = |id: &str| Vanished {
            id: id.into(),
            silent_for_secs: 11,
            reason: "no sign of life for 11s, threshold 10s".into(),
        };
        let found = silent_withdrawn(&pool, &["dev-c", "dev-a"], 111, 10);
        assert_eq!(found, vec![lost("dev-a"), lost("dev-c")]);
        assert_eq!(retired_ids(&pool), vec!["dev-a", "dev-c"]);
        assert_eq!(pool.last_seen(&did("dev-a")), Some(100));
    }

    #[test]
    fn at_threshold_or_after_a_heartbeat_it_is_not_reported() {
        let mut pool = withdrawn(&["dev-a"]);
        assert!(silent_withdrawn(&pool, &["dev-a"], 110, 10).is_empty());
        assert_eq!(heartbeat_withdrawn(&mut pool, &did("dev-a"), 105), Ok(()));
        assert!(silent_withdrawn(&pool, &["dev-a"], 115, 10).is_empty());
        assert_eq!(pool.state(&did("dev-a")), Some(PoolState::Retired));
        assert_eq!(pool.last_seen(&did("dev-a")), Some(105));
    }

    #[test]
    fn without_runs_or_still_in_pool_is_not_reported() {
        let mut pool = withdrawn(&["dev-a"]);
        pooled(&mut pool, "dev-b");
        assert!(silent_withdrawn(&pool, &["dev-b"], 1000, 10).is_empty());
        assert_eq!(retired_ids(&pool), vec!["dev-a"]);
    }

    #[test]
    fn heartbeat_withdrawn_on_in_pool_and_unknown_is_a_typed_error() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-b");
        assert_eq!(
            heartbeat_withdrawn(&mut pool, &did("dev-b"), 200),
            Err(PoolError::IllegalTransition {
                id: "dev-b".into(),
                from: PoolState::InPool
            })
        );
        assert_eq!(
            heartbeat_withdrawn(&mut pool, &did("dev-z"), 200),
            Err(PoolError::UnknownDevice("dev-z".into()))
        );
        assert_eq!(pool.state(&did("dev-b")), Some(PoolState::InPool));
        assert_eq!(pool.last_seen(&did("dev-b")), Some(100));
    }
}
