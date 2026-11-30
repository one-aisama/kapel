//! Device pool rebuilt from journal events.

use crate::base::draft;
use kapel_device::{DeviceCard, DeviceId, Pool, PoolState, Verdict};
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use serde_json::Value;

/// R-060, R-099: a pool change as an event of the device; kinds are `device_added`,
/// `device_confirmed`, `device_rejected`, `device_vanished` and `device_retired`.
pub fn device_event(kind: &str, id: &DeviceId, data: Value) -> Event {
    let mut event = draft(kind, Role::Program, None, data);
    event.device = Some(id.as_str().to_string());
    event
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
}
