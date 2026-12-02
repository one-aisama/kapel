//! The device pool of the loop: rebuilt from the journal, shown as views (R-060, R-062, R-067).

use crate::devcard::cards_from_events;
use kapel_device::fit::Load;
use kapel_device::{DeviceId, Os, Pool};
use kapel_journal::Recorded;
use kapel_runs::device::DeviceView;
use kapel_runs::run::Os as RunOs;
use kapel_wire::device::rebuild_pool;
use std::collections::BTreeMap;

pub struct DevicePool {
    pub pool: Pool,
}

impl DevicePool {
    /// The pool as the journal left it.
    pub fn rebuild(events: &[Recorded], project: &str) -> Self {
        let cards = cards_from_events(events, project);
        DevicePool {
            pool: rebuild_pool(&cards, events),
        }
    }

    /// One view per device in the pool; a device without a load is idle.
    pub fn views(&self, loads: &BTreeMap<String, Load>) -> Vec<DeviceView> {
        let mut views = Vec::new();
        for name in self.pool.in_pool_ids() {
            let Some(card) = DeviceId::new(name).ok().and_then(|id| self.pool.card(&id)) else {
                continue;
            };
            let load = loads.get(name).copied().unwrap_or_default();
            let cores = u64::from(card.processor.cores);
            let free_cores = u64::from(card.processor.cores.saturating_sub(load.busy_cores));
            views.push(DeviceView {
                name: name.to_owned(),
                os: match card.os {
                    Os::Linux => RunOs::Linux,
                    Os::Windows => RunOs::Windows,
                    Os::Macos => RunOs::Macos,
                },
                programs: card.programs.keys().cloned().collect(),
                total_memory_mb: card.memory_mib,
                free_memory_mb: card.memory_mib.saturating_sub(load.used_memory_mib),
                free_cpu_percent: (free_cores * 100).checked_div(cores).unwrap_or(100) as u8,
            });
        }
        views
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use kapel_wire::device::device_event;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn added(core: &mut Core, name: &str) -> R {
        let id = DeviceId::new(name).map_err(|e| e.to_string())?;
        let data = json!({
            "os": "linux", "os_version": "1", "memory_mib": 8000, "cores": 4, "cpu_model": "m",
            "programs": {"git": "2"}, "env_version": "1", "projects": ["p"], "kind": "own",
        });
        core.record(device_event("device_added", &id, data))?;
        core.record(device_event("device_confirmed", &id, json!({})))?;
        Ok(())
    }

    fn open(tag: &str) -> Result<(Core, std::path::PathBuf), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-devpool-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok((Core::open(&dir.join("journal.jsonl"))?, dir))
    }

    #[test]
    fn load_lessens_free_memory_and_retired_has_no_view() -> R {
        let (mut core, dir) = open("load")?;
        added(&mut core, "a")?;
        added(&mut core, "b")?;
        let load = Load {
            used_memory_mib: 3000,
            busy_cores: 1,
            sessions: 1,
        };
        let loads = BTreeMap::from([("a".to_owned(), load)]);
        let views = DevicePool::rebuild(core.events_after(0), "p").views(&loads);
        let free: Vec<_> = views.iter().map(|v| (v.free_memory_mb, v.free_cpu_percent)).collect();
        assert_eq!(free, [(5000, 75), (8000, 100)]);
        let id = DeviceId::new("a").map_err(|e| e.to_string())?;
        core.record(device_event("device_retired", &id, json!({})))?;
        let views = DevicePool::rebuild(core.events_after(0), "p").views(&loads);
        assert_eq!(views.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["b"]);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
