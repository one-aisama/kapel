//! The device cards and machines of the served core, rebuilt from the journal (R-120, R-137).

use crate::devcard::cards_from_events;
use crate::runmirror::RunMirror;
use kapel_device::DeviceCard;
use kapel_journal::Recorded;
use kapel_link::Machine;

/// The cards of the devices as the served project knows them.
pub fn cards(events: &[Recorded], served: Option<&str>) -> Vec<DeviceCard> {
    cards_from_events(events, served.unwrap_or_default())
}

/// One machine for every device of the journal; a figure that nothing measures stays absent.
pub fn machines(events: &[Recorded], served: Option<&str>) -> Vec<Machine> {
    let cards = cards(events, served);
    let runs = served.map(|project| RunMirror::from_events(events, project).list);
    let machine = |row: kapel_link::DeviceRow| {
        let busy = runs
            .as_ref()
            .and_then(|list| u32::try_from(list.running_on(&row.id).len()).ok());
        // The card of the local device holds placeholders.
        let card = cards
            .iter()
            .find(|card| card.id.as_str() == row.id && row.id != "local");
        Machine {
            busy,
            places: None,
            memory_used_mb: None,
            memory_total_mb: card.map(|card| card.memory_mib),
            cpu_percent: None,
            name: row.id,
            state: row.state,
        }
    };
    kapel_pages::connect::devices(events).into_iter().map(machine).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use kapel_device::DeviceId;
    use kapel_runs::run::RunId;
    use kapel_wire::device::device_event;
    use kapel_wire::runevents::{record_run_queued, record_run_started};
    use serde_json::json;

    #[test]
    fn an_ssh_device_shows_its_memory_and_runs_and_the_local_one_no_memory() -> Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-pagesdevices-{}.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        let mut core = Core::open(&path)?;
        let far = json!({"os": "linux", "os_version": "1", "memory_mib": 4096, "cores": 8, "cpu_model": "cpu-x",
            "programs": {}, "env_version": "1", "projects": ["demo"], "kind": "own"});
        for (device, data) in [("far", far), ("local", json!({"os": "linux"}))] {
            let id = DeviceId::new(device).map_err(|why| format!("{why:?}"))?;
            core.record(device_event("device_added", &id, data))?;
        }
        record_run_queued(&mut core, "demo", RunId(1), "U-1")?;
        record_run_started(&mut core, "demo", RunId(1), "U-1", "far")?;
        let events = core.events_after(0);
        let found: Vec<_> = machines(events, Some("demo"))
            .into_iter()
            .map(|m| (m.name, m.state, m.busy, m.memory_total_mb))
            .collect();
        let row = |name: &str, busy, memory| (name.to_string(), "checking".to_string(), Some(busy), memory);
        assert_eq!(found, [row("far", 1, Some(4096)), row("local", 0, None)]);
        assert_eq!(cards(events, Some("demo")).len(), 2);
        std::fs::remove_file(&path)?;
        Ok(())
    }
}
