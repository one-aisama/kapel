//! Device pool rebuilt from journal events.

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_device::vanish::{Vanished, heartbeat, sweep};
use kapel_device::{DeviceCard, DeviceId, Pool, PoolState, Verdict};
use kapel_journal::{Event, KAPEL_WIDE, Recorded};
use kapel_model::Role;
use serde_json::{Value, json};

/// R-060, R-099: a pool change as an event of the device; kinds are `device_added`,
/// `device_confirmed`, `device_rejected`, `device_vanished`, `device_retired` and `device_reconnected`.
pub fn device_event(kind: &str, id: &DeviceId, data: Value) -> Event {
    let mut event = draft_in(KAPEL_WIDE, kind, Role::Program, None, data);
    event.device = Some(id.as_str().to_string());
    event
}

/// Why a device was not connected again.
#[derive(Debug, thiserror::Error)]
pub enum ReconnectError {
    #[error("the device is not withdrawn")]
    NotWithdrawn,
    #[error("{0}")]
    Core(#[from] CoreError),
}

/// R-137, R-099: the owner connects a withdrawn device again; it must pass the check again.
/// Journal first: when the write fails, the pool stays as before.
pub fn reconnect_device(core: &mut Core, pool: &mut Pool, card: DeviceCard, now: u64) -> Result<(), ReconnectError> {
    if pool.state(&card.id) != Some(PoolState::Retired) {
        return Err(ReconnectError::NotWithdrawn);
    }
    let mut event = device_event("device_reconnected", &card.id, json!({}));
    event.who.role = Role::Owner;
    core.record(event)?;
    // A retired device is known, so the pool cannot refuse the reconnection.
    let _reconnected = pool.reconnect(card, now);
    Ok(())
}

/// R-062, R-063, R-099: sweeps the pool for silent devices and records one `device_vanished` event for each.
/// Journal first: when a write fails, the pool stays as before.
/// The journal is append-only, so events written before the failing one stay.
pub fn sweep_and_record(
    core: &mut Core,
    pool: &mut Pool,
    now: u64,
    threshold_secs: u64,
) -> Result<Vec<Vanished>, CoreError> {
    let (vanished, ()) = sweep_or_restore(pool, now, threshold_secs, |swept| record_vanished(core, swept))?;
    Ok(vanished)
}

/// R-063, R-099: sweeps the pool, then runs `write`; when it fails, every swept device gets its previous state back.
pub(crate) fn sweep_or_restore<T>(
    pool: &mut Pool,
    now: u64,
    threshold_secs: u64,
    write: impl FnOnce(&[Vanished]) -> Result<T, CoreError>,
) -> Result<(Vec<Vanished>, T), CoreError> {
    let in_pool: Vec<String> = pool.in_pool_ids().into_iter().map(str::to_owned).collect();
    let vanished = sweep(pool, now, threshold_secs);
    match write(&vanished) {
        Ok(written) => Ok((vanished, written)),
        Err(error) => {
            for v in &vanished {
                let Ok(id) = DeviceId::new(&v.id) else {
                    continue;
                };
                let previous = if in_pool.contains(&v.id) {
                    PoolState::InPool
                } else {
                    PoolState::Checking
                };
                if let Some(seen) = pool.last_seen(&id) {
                    // A swept device is known and not retired, so the restore cannot be refused.
                    let _restored = pool.restore(&id, previous, seen);
                }
            }
            Err(error)
        }
    }
}

/// Records one `device_vanished` event for each device.
pub(crate) fn record_vanished(core: &mut Core, vanished: &[Vanished]) -> Result<(), CoreError> {
    for v in vanished {
        let Ok(id) = DeviceId::new(&v.id) else {
            continue;
        };
        let data = json!({"reason": v.reason, "silent_for_secs": v.silent_for_secs});
        core.record(device_event("device_vanished", &id, data))?;
    }
    Ok(())
}

/// R-062, R-063: the pool as the journal left it; unknown ids and steps that fail are skipped.
/// A vanished device that is added again gives a sign of life and goes to checking.
pub fn rebuild_pool(cards: &[DeviceCard], events: &[Recorded]) -> Pool {
    let mut pool = Pool::new();
    for rec in events {
        let event = rec.event();
        let Some(id) = event.device.as_deref().and_then(|d| DeviceId::new(d).ok()) else {
            continue;
        };
        let now = rec.at_ms() / 1000;
        let _skipped = match event.kind.as_str() {
            "device_added" if pool.state(&id) == Some(PoolState::Vanished) => heartbeat(&mut pool, &id, now),
            "device_added" => match cards.iter().find(|c| c.id == id) {
                Some(card) => pool.add(card.clone(), now),
                None => continue,
            },
            "device_confirmed" => pool.apply_check(&id, Verdict::Confirmed),
            "device_rejected" => pool.recheck(&id),
            "device_retired" => pool.retire(&id),
            "device_reconnected" => match cards.iter().find(|c| c.id == id) {
                Some(card) => pool.reconnect(card.clone(), now),
                None => continue,
            },
            "device_vanished" => pool.restore(&id, PoolState::Vanished, now),
            _ => continue,
        };
    }
    pool
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_device::parse_devices;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn id(s: &str) -> Result<DeviceId, Box<dyn std::error::Error>> {
        Ok(DeviceId::new(s).map_err(|e| e.to_string())?)
    }

    fn card(id: &str) -> String {
        format!(
            "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1.0\"\nmemory_mib = 1024\n\
             env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
             [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\ngit = \"2.50\"\n"
        )
    }

    /// Records the steps (kind, device) in a fresh journal and rebuilds the pool from it.
    fn run(name: &str, steps: &[(&str, &str)]) -> Result<Pool, Box<dyn std::error::Error>> {
        let dir = TestDir::new("device", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (kind, dev) in steps {
            core.record(device_event(kind, &id(dev)?, json!({})))?;
        }
        let cards = parse_devices(&format!("{}{}", card("a"), card("b"))).map_err(|e| e.to_string())?;
        let pool = rebuild_pool(&cards, core.events_after(0));
        Ok(pool)
    }

    #[test]
    fn a_vanished_device_leaves_the_pool() -> R {
        let steps = [
            ("device_added", "a"),
            ("device_added", "b"),
            ("device_confirmed", "a"),
            ("device_confirmed", "b"),
            ("device_vanished", "a"),
        ];
        assert_eq!(run("vanish", &steps)?.in_pool_ids(), vec!["b"]);
        Ok(())
    }

    #[test]
    fn a_vanished_device_added_again_is_checking() -> R {
        let steps = [
            ("device_added", "a"),
            ("device_confirmed", "a"),
            ("device_vanished", "a"),
            ("device_added", "a"),
            ("device_rejected", "a"),
        ];
        let pool = run("added-again", &steps)?;
        assert_eq!(pool.state(&id("a")?), Some(PoolState::Checking));
        assert!(pool.in_pool_ids().is_empty());
        Ok(())
    }

    #[test]
    fn a_vanished_device_added_and_confirmed_is_in_the_pool() -> R {
        let steps = [
            ("device_added", "a"),
            ("device_confirmed", "a"),
            ("device_vanished", "a"),
            ("device_added", "a"),
            ("device_confirmed", "a"),
        ];
        assert_eq!(run("back", &steps)?.in_pool_ids(), vec!["a"]);
        Ok(())
    }

    #[test]
    fn a_rejected_device_leaves_the_pool_until_confirmed_again() -> R {
        let mut steps = vec![
            ("device_added", "a"),
            ("device_confirmed", "a"),
            ("device_rejected", "a"),
        ];
        assert!(run("reject", &steps)?.in_pool_ids().is_empty());
        steps.push(("device_confirmed", "a"));
        assert_eq!(run("reject-confirm", &steps)?.in_pool_ids(), vec!["a"]);
        Ok(())
    }

    #[test]
    fn a_retired_device_is_final() -> R {
        let steps = [
            ("device_added", "a"),
            ("device_confirmed", "a"),
            ("device_retired", "a"),
            ("device_vanished", "a"),
            ("device_added", "a"),
            ("device_confirmed", "a"),
        ];
        let id = id("a")?;
        assert_eq!(run("retire", &steps)?.state(&id), Some(PoolState::Retired));
        Ok(())
    }

    #[test]
    fn the_same_journal_gives_the_same_states() -> R {
        let dir = TestDir::new("device", "twice")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (kind, dev) in [("device_added", "a"), ("device_confirmed", "a"), ("device_added", "zz")] {
            core.record(device_event(kind, &id(dev)?, json!({})))?;
        }
        let cards = parse_devices(&format!("{}{}", card("a"), card("b"))).map_err(|e| e.to_string())?;
        let (first, second) = (
            rebuild_pool(&cards, core.events_after(0)),
            rebuild_pool(&cards, core.events_after(0)),
        );
        let id = id("a")?;
        assert_eq!(first.state(&id), Some(PoolState::InPool));
        assert_eq!(first.state(&id), second.state(&id));
        assert_eq!(first.last_seen(&id), second.last_seen(&id));
        Ok(())
    }

    /// A live pool with devices `a` (last seen at 10) and `b` (last seen at 1000), and a fresh journal.
    fn live(name: &str) -> Result<(TestDir, Core, Pool), Box<dyn std::error::Error>> {
        let dir = TestDir::new("device", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let cards = parse_devices(&format!("{}{}", card("a"), card("b"))).map_err(|e| e.to_string())?;
        let mut pool = Pool::new();
        for (card, seen) in cards.iter().zip([10, 1000]) {
            pool.add(card.clone(), seen).map_err(|e| format!("{e:?}"))?;
            core.record(device_event("device_added", &card.id, json!({})))?;
            pool.apply_check(&card.id, Verdict::Confirmed)
                .map_err(|e| format!("{e:?}"))?;
            core.record(device_event("device_confirmed", &card.id, json!({})))?;
        }
        Ok((dir, core, pool))
    }

    fn vanished_events(core: &Core) -> Vec<Option<String>> {
        let all = core.events_after(0).iter().map(|r| r.event());
        all.filter(|e| e.kind == "device_vanished")
            .map(|e| e.device.clone())
            .collect()
    }

    #[test]
    fn a_silent_device_vanishes_and_is_journaled() -> R {
        let (_dir, mut core, mut pool) = live("sweep")?;
        let gone = sweep_and_record(&mut core, &mut pool, 1010, 100)?;
        assert_eq!(gone.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), vec!["a"]);
        assert_eq!(vanished_events(&core), vec![Some("a".to_string())]);
        let mut events = core
            .events_after(0)
            .iter()
            .map(|r| r.event())
            .filter(|e| e.device.is_some());
        assert!(events.all(|e| e.project == KAPEL_WIDE));
        assert_eq!(pool.state(&id("a")?), Some(PoolState::Vanished));
        assert_eq!(pool.state(&id("b")?), Some(PoolState::InPool));
        Ok(())
    }

    #[test]
    fn a_fresh_pool_records_nothing() -> R {
        let (_dir, mut core, mut pool) = live("fresh")?;
        assert!(sweep_and_record(&mut core, &mut pool, 1010, 10_000)?.is_empty());
        assert!(vanished_events(&core).is_empty());
        Ok(())
    }

    #[test]
    fn sweeping_twice_records_the_device_once() -> R {
        let (_dir, mut core, mut pool) = live("twice-sweep")?;
        sweep_and_record(&mut core, &mut pool, 1010, 100)?;
        assert!(sweep_and_record(&mut core, &mut pool, 1020, 100)?.is_empty());
        assert_eq!(vanished_events(&core).len(), 1);
        Ok(())
    }

    #[test]
    fn a_failed_write_leaves_the_pool_as_before() -> R {
        let (dir, mut core, mut pool) = live("fail-sweep")?;
        pool.recheck(&id("b")?).map_err(|e| format!("{e:?}"))?;
        let mut last = draft_in("kapel", "note", Role::Program, None, json!({}));
        last.seq = u64::MAX - 1;
        core.append(last)?;
        assert!(sweep_and_record(&mut core, &mut pool, 2000, 100).is_err());
        assert_eq!(vanished_events(&core), vec![Some("a".to_string())]);
        assert_eq!(pool.state(&id("a")?), Some(PoolState::InPool));
        assert_eq!(pool.state(&id("b")?), Some(PoolState::Checking));
        assert_eq!(pool.last_seen(&id("a")?), Some(10));
        assert_eq!(pool.last_seen(&id("b")?), Some(1000));
        let mut fresh = Core::open(&dir.join("fresh.jsonl"))?;
        let gone = sweep_and_record(&mut fresh, &mut pool, 2000, 100)?;
        assert_eq!(gone.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        Ok(())
    }

    #[test]
    fn the_rebuilt_pool_agrees_with_the_live_pool() -> R {
        let (_dir, mut core, mut pool) = live("agree")?;
        let cards = parse_devices(&format!("{}{}", card("a"), card("b"))).map_err(|e| e.to_string())?;
        sweep_and_record(&mut core, &mut pool, 1010, 100)?;
        let rebuilt = rebuild_pool(&cards, core.events_after(0));
        for name in ["a", "b"] {
            assert_eq!(rebuilt.state(&id(name)?), pool.state(&id(name)?));
        }
        Ok(())
    }

    #[test]
    fn a_withdrawn_device_is_connected_again_by_the_owner() -> R {
        let (_dir, mut core, mut pool) = live("reconnect")?;
        let cards = parse_devices(&format!("{}{}", card("a"), card("b"))).map_err(|e| e.to_string())?;
        let a = id("a")?;
        pool.retire(&a).map_err(|e| format!("{e:?}"))?;
        core.record(device_event("device_retired", &a, json!({})))?;
        reconnect_device(&mut core, &mut pool, cards[0].clone(), 2000)?;
        let rebuilt = rebuild_pool(&cards, core.events_after(0));
        assert_eq!(pool.state(&a), Some(PoolState::Checking));
        assert_eq!(rebuilt.state(&a), Some(PoolState::Checking));
        let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
        let history = events.iter().filter(|e| e.device.as_deref() == Some("a"));
        assert_eq!(
            history.map(|e| e.kind.as_str()).collect::<Vec<_>>(),
            [
                "device_added",
                "device_confirmed",
                "device_retired",
                "device_reconnected"
            ]
        );
        let last = events.last().ok_or("no events")?;
        assert_eq!(last.who.role, Role::Owner);
        assert_eq!(last.data, Some(json!({})));
        pool.apply_check(&a, Verdict::Confirmed).map_err(|e| format!("{e:?}"))?;
        core.record(device_event("device_confirmed", &a, json!({})))?;
        let rebuilt = rebuild_pool(&cards, core.events_after(0));
        assert_eq!(pool.state(&a), Some(PoolState::InPool));
        assert_eq!(rebuilt.state(&a), Some(PoolState::InPool));
        Ok(())
    }

    #[test]
    fn a_failed_write_leaves_a_withdrawn_device_withdrawn() -> R {
        let (_dir, mut core, mut pool) = live("fail-reconnect")?;
        let cards = parse_devices(&card("a")).map_err(|e| e.to_string())?;
        let a = id("a")?;
        pool.retire(&a).map_err(|e| format!("{e:?}"))?;
        // No seq follows the maximum, so the one record of the reconnection fails.
        let mut last = draft_in("kapel", "note", Role::Program, None, json!({}));
        last.seq = u64::MAX;
        core.append(last)?;
        let before = core.events_after(0).len();
        let result = reconnect_device(&mut core, &mut pool, cards[0].clone(), 2000);
        assert!(matches!(result, Err(ReconnectError::Core(CoreError::SeqExhausted))));
        assert_eq!(core.events_after(0).len(), before);
        assert_eq!(pool.state(&a), Some(PoolState::Retired));
        Ok(())
    }

    #[test]
    fn reconnecting_an_unknown_or_in_pool_device_writes_nothing() -> R {
        let (_dir, mut core, mut pool) = live("reconnect-refused")?;
        let cards = parse_devices(&format!("{}{}", card("a"), card("z"))).map_err(|e| e.to_string())?;
        let before = core.events_after(0).len();
        for card in cards {
            let result = reconnect_device(&mut core, &mut pool, card, 2000);
            assert!(matches!(result, Err(ReconnectError::NotWithdrawn)));
        }
        assert_eq!(core.events_after(0).len(), before);
        assert_eq!(pool.state(&id("a")?), Some(PoolState::InPool));
        assert_eq!(pool.last_seen(&id("a")?), Some(10));
        assert_eq!(pool.state(&id("z")?), None);
        Ok(())
    }
}
