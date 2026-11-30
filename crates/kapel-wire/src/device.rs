//! Device pool rebuilt from journal events.

use crate::base::draft;
use kapel_core::core::{Core, CoreError};
use kapel_device::vanish::{Vanished, sweep};
use kapel_device::{DeviceCard, DeviceId, Pool, PoolState, Verdict};
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use serde_json::{Value, json};

/// R-060, R-099: a pool change as an event of the device; kinds are `device_added`,
/// `device_confirmed`, `device_rejected`, `device_vanished` and `device_retired`.
pub fn device_event(kind: &str, id: &DeviceId, data: Value) -> Event {
    let mut event = draft(kind, Role::Program, None, data);
    event.device = Some(id.as_str().to_string());
    event
}

/// R-062, R-063, R-099: sweeps the pool for silent devices and records one `device_vanished` event for each.
pub fn sweep_and_record(
    core: &mut Core,
    pool: &mut Pool,
    now: u64,
    threshold_secs: u64,
) -> Result<Vec<Vanished>, CoreError> {
    let vanished = sweep(pool, now, threshold_secs);
    for v in &vanished {
        let Ok(id) = DeviceId::new(&v.id) else {
            continue;
        };
        let data = json!({"reason": v.reason, "silent_for_secs": v.silent_for_secs});
        core.record(device_event("device_vanished", &id, data))?;
    }
    Ok(vanished)
}

/// R-062, R-063: the pool as the journal left it; unknown ids and steps that fail are skipped.
pub fn rebuild_pool(cards: &[DeviceCard], events: &[Recorded]) -> Pool {
    let mut pool = Pool::new();
    for rec in events {
        let event = rec.event();
        let Some(id) = event.device.as_deref().and_then(|d| DeviceId::new(d).ok()) else {
            continue;
        };
        let now = rec.at_ms() / 1000;
        let _skipped = match event.kind.as_str() {
            "device_added" => match cards.iter().find(|c| c.id == id) {
                Some(card) => pool.add(card.clone(), now),
                None => continue,
            },
            "device_confirmed" => pool.apply_check(&id, Verdict::Confirmed),
            "device_retired" => pool.retire(&id),
            "device_vanished" => pool.restore(&id, PoolState::Vanished, now),
            _ => continue,
        };
    }
    pool
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let dir = std::env::temp_dir().join(format!("kapel-wire-device-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (kind, dev) in steps {
            core.record(device_event(kind, &id(dev)?, json!({})))?;
        }
        let cards = parse_devices(&format!("{}{}", card("a"), card("b"))).map_err(|e| e.to_string())?;
        let pool = rebuild_pool(&cards, core.events_after(0));
        std::fs::remove_dir_all(&dir)?;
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
    fn a_retired_device_is_final() -> R {
        let steps = [
            ("device_added", "a"),
            ("device_confirmed", "a"),
            ("device_retired", "a"),
            ("device_vanished", "a"),
            ("device_confirmed", "a"),
        ];
        let id = id("a")?;
        assert_eq!(run("retire", &steps)?.state(&id), Some(PoolState::Retired));
        Ok(())
    }

    #[test]
    fn the_same_journal_gives_the_same_states() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-wire-device-{}-twice", std::process::id()));
        std::fs::create_dir_all(&dir)?;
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
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    /// A live pool with devices `a` (last seen at 10) and `b` (last seen at 1000), and a fresh journal.
    fn live(name: &str) -> Result<(Core, Pool, std::path::PathBuf), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-device-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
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
        Ok((core, pool, dir))
    }

    fn vanished_events(core: &Core) -> Vec<Option<String>> {
        let all = core.events_after(0).iter().map(|r| r.event());
        all.filter(|e| e.kind == "device_vanished")
            .map(|e| e.device.clone())
            .collect()
    }

    #[test]
    fn a_silent_device_vanishes_and_is_journaled() -> R {
        let (mut core, mut pool, dir) = live("sweep")?;
        let gone = sweep_and_record(&mut core, &mut pool, 1010, 100)?;
        assert_eq!(gone.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), vec!["a"]);
        assert_eq!(vanished_events(&core), vec![Some("a".to_string())]);
        assert_eq!(pool.state(&id("a")?), Some(PoolState::Vanished));
        assert_eq!(pool.state(&id("b")?), Some(PoolState::InPool));
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_fresh_pool_records_nothing() -> R {
        let (mut core, mut pool, dir) = live("fresh")?;
        assert!(sweep_and_record(&mut core, &mut pool, 1010, 10_000)?.is_empty());
        assert!(vanished_events(&core).is_empty());
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn sweeping_twice_records_the_device_once() -> R {
        let (mut core, mut pool, dir) = live("twice-sweep")?;
        sweep_and_record(&mut core, &mut pool, 1010, 100)?;
        assert!(sweep_and_record(&mut core, &mut pool, 1020, 100)?.is_empty());
        assert_eq!(vanished_events(&core).len(), 1);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn the_rebuilt_pool_agrees_with_the_live_pool() -> R {
        let (mut core, mut pool, dir) = live("agree")?;
        let cards = parse_devices(&format!("{}{}", card("a"), card("b"))).map_err(|e| e.to_string())?;
        sweep_and_record(&mut core, &mut pool, 1010, 100)?;
        let rebuilt = rebuild_pool(&cards, core.events_after(0));
        for name in ["a", "b"] {
            assert_eq!(rebuilt.state(&id(name)?), pool.state(&id(name)?));
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
