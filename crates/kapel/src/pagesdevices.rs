//! The device cards and machines of the served core, rebuilt from the journal (R-120, R-137).

use crate::devcard::{cards_from_events, install_line};
use crate::runmirror::RunMirror;
use kapel_device::{DeviceCard, DeviceId, Load};
use kapel_journal::Recorded;
use kapel_link::Machine;
use kapel_wire::deviceplaces::places_set;
use std::collections::BTreeMap;

/// The cards of the devices as the served project knows them; the system version ends with the install line.
pub fn cards(events: &[Recorded], served: Option<&str>) -> Vec<DeviceCard> {
    let mut cards = cards_from_events(events, served.unwrap_or_default());
    // The short card of the local device lists no programs, so nothing is known to be lacking there.
    for card in cards.iter_mut().filter(|card| card.os_version != "local") {
        if let Some(line) = install_line(events, card) {
            card.os_version = format!("{}; {line}", card.os_version);
        }
    }
    cards
}

/// The cores the latest `device_added` of the device records; a short card may record them or not.
fn recorded_cores(events: &[Recorded], device: &str) -> Option<u32> {
    let mut latest = events.iter().rev().map(Recorded::event);
    let added = latest.find(|e| e.kind == "device_added" && e.device.as_deref() == Some(device))?;
    u32::try_from(added.data.as_ref()?.get("cores")?.as_u64()?).ok()
}

/// One machine for every device of the journal; a figure that nothing measures stays absent.
pub fn machines(events: &[Recorded], served: Option<&str>, loads: &BTreeMap<String, Load>) -> Vec<Machine> {
    let cards = cards(events, served);
    // R-060: the devices are common to all projects, so the runs of all of them are counted.
    let runs = RunMirror::of_all_projects(events).list;
    let machine = |row: kapel_link::DeviceRow| {
        let busy = u32::try_from(runs.running_on(&row.id).len()).ok();
        // The short card of the local device holds placeholders.
        let card = cards
            .iter()
            .find(|card| card.id.as_str() == row.id && !(row.id == "local" && card.os_version == "local"));
        let measured = card.zip(loads.get(&row.id));
        let busy_percent = |(card, load): (&DeviceCard, &Load)| {
            let percent = (u64::from(load.busy_cores) * 100).checked_div(u64::from(card.processor.cores))?;
            u32::try_from(percent).ok()
        };
        let owner = DeviceId::new(row.id.as_str())
            .ok()
            .and_then(|id| places_set(events, &id));
        let cores = || {
            card.map(|card| card.processor.cores)
                .or_else(|| recorded_cores(events, &row.id))
        };
        Machine {
            busy,
            places: owner.or_else(cores),
            memory_used_mb: measured.map(|(_, load)| load.used_memory_mib),
            memory_total_mb: card.map(|card| card.memory_mib),
            cpu_percent: measured.and_then(busy_percent),
            name: row.id,
            state: row.state,
        }
    };
    kapel_pages::connect::devices(events, &[])
        .into_iter()
        .map(machine)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::devbeat::Alive;
    #[cfg(unix)]
    use crate::devdesk::DeviceDesk;
    #[cfg(unix)]
    use crate::devload::Meter;
    #[cfg(unix)]
    use crate::serve::tests::sample;
    #[cfg(unix)]
    use crate::serve::{ServeOptions, build_driver, pages};
    use kapel_core::core::Core;
    #[cfg(unix)]
    use kapel_link::{Page, Query};
    use kapel_runs::run::RunId;
    use kapel_wire::device::device_event;
    use kapel_wire::deviceplaces::set_places;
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
        record_run_queued(&mut core, "second", RunId(2), "U-2")?;
        record_run_started(&mut core, "second", RunId(2), "U-2", "far")?;
        let events = core.events_after(0);
        let found: Vec<_> = machines(events, Some("demo"), &BTreeMap::new())
            .into_iter()
            .map(|m| (m.name, m.state, m.busy, m.memory_total_mb))
            .collect();
        let row = |name: &str, busy, memory| (name.to_string(), "checking".to_string(), Some(busy), memory);
        assert_eq!(found, [row("far", 2, Some(4096)), row("local", 0, None)]);
        assert_eq!(cards(events, Some("demo")).len(), 2);
        std::fs::remove_file(&path)?;
        Ok(())
    }

    #[test]
    fn places_are_the_owners_setting_else_the_cores_of_the_card() -> Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-pagesplaces-{}.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        let mut core = Core::open(&path)?;
        let far = json!({"os": "linux", "os_version": "1", "memory_mib": 4096, "cores": 8, "cpu_model": "cpu-x",
            "programs": {}, "env_version": "1", "projects": ["demo"], "kind": "own"});
        let id = DeviceId::new("far").map_err(|why| format!("{why:?}"))?;
        let local = DeviceId::new("local").map_err(|why| format!("{why:?}"))?;
        core.record(device_event("device_added", &id, far))?;
        core.record(device_event("device_added", &local, json!({"os": "linux"})))?;
        let places = |core: &Core| -> Vec<_> {
            let found = machines(core.events_after(0), Some("demo"), &BTreeMap::new());
            found.into_iter().map(|m| (m.name, m.places)).collect()
        };
        let both = |far, local| [("far".to_string(), far), ("local".to_string(), local)];
        assert_eq!(places(&core), both(Some(8), None));
        set_places(&mut core, &id, 3)?;
        assert_eq!(places(&core), both(Some(3), None));
        set_places(&mut core, &local, 2)?;
        assert_eq!(places(&core), both(Some(3), Some(2)));
        std::fs::remove_file(&path)?;
        Ok(())
    }

    #[test]
    fn a_short_local_card_with_recorded_cores_shows_them() -> Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-pagescores-{}.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        let mut core = Core::open(&path)?;
        let local = DeviceId::new("local").map_err(|why| format!("{why:?}"))?;
        core.record(device_event("device_added", &local, json!({"os": "linux", "cores": 4})))?;
        let found = machines(core.events_after(0), Some("demo"), &BTreeMap::new());
        assert_eq!(found.into_iter().map(|m| m.places).collect::<Vec<_>>(), [Some(4)]);
        std::fs::remove_file(&path)?;
        Ok(())
    }

    /// Every device gives its sign of life.
    #[cfg(unix)]
    struct Up;

    #[cfg(unix)]
    impl Alive for Up {
        fn alive(&mut self, _device: &str) -> bool {
            true
        }
    }

    /// A stand-in meter with the same load for every device.
    #[cfg(unix)]
    struct Steady;

    #[cfg(unix)]
    impl Meter for Steady {
        fn measure(&mut self, _card: &DeviceCard) -> Option<Load> {
            Some(Load {
                used_memory_mib: 1024,
                busy_cores: 6,
                sessions: 0,
            })
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_served_processes_page_shows_the_measured_load_after_a_turn() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, repo) = sample("pageloads")?;
        // Without units the turn starts no session.
        std::fs::write(repo.join("plan.toml"), "wave = 1\n")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let options = ServeOptions {
            project: repo,
            config_text: "usage_assumed_percent = 10".into(),
            claude: "claude".into(),
        };
        let driver = build_driver(&mut core, options)?;
        let far = json!({"os": "linux", "os_version": "1", "memory_mib": 4096, "cores": 8, "cpu_model": "cpu-x",
            "programs": {}, "env_version": "1", "projects": ["demo"], "kind": "own"});
        let local = DeviceId::new("local").map_err(|why| format!("{why:?}"))?;
        let id = DeviceId::new("far").map_err(|why| format!("{why:?}"))?;
        core.record(device_event("device_added", &id, far.clone()))?;
        core.record(device_event("device_confirmed", &id, json!({})))?;
        core.record(device_event("device_added", &local, json!({"os": "linux"})))?;
        core.record(device_event("device_confirmed", &local, json!({})))?;
        let desk = DeviceDesk::open(&mut core, "demo", Box::new(Up))?.with_meter(Box::new(Steady));
        let mut driver = driver.with_desk(desk);
        assert!(driver.turn(&mut core).iter().all(Result::is_ok));
        let mut live = pages(Some(&driver));
        let mut shown = |core: &mut Core| -> Result<Vec<_>, Box<dyn std::error::Error>> {
            let page = live.page(core, &Query::Processes).map_err(|why| format!("{why:?}"))?;
            let Page::Processes(processes) = page else {
                return Err(format!("not the processes page: {page:?}").into());
            };
            let figures = processes.machines.into_iter();
            Ok(figures
                .map(|m| (m.name, m.memory_used_mb, m.memory_total_mb, m.cpu_percent))
                .collect())
        };
        let measured = |name: &str| (name.to_string(), Some(1024), Some(4096), Some(75));
        let short = ("local".to_string(), None, None, None);
        assert_eq!(shown(&mut core)?, [measured("far"), short]);
        // A full card of the local device gives its figures like any other.
        core.record(device_event("device_added", &local, far))?;
        assert_eq!(shown(&mut core)?, [measured("far"), measured("local")]);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_devices_page_names_the_missing_tool_only_where_it_is_lacking() -> Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-pagesinstall-{}.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        let mut core = Core::open(&path)?;
        for (device, programs) in [("bare", json!({})), ("full", json!({"zip": "3"}))] {
            let id = DeviceId::new(device).map_err(|why| format!("{why:?}"))?;
            let data = json!({"os": "linux", "os_version": "1", "memory_mib": 4096, "cores": 8, "cpu_model": "cpu-x",
                "programs": programs, "env_version": "1", "projects": ["demo"], "kind": "own"});
            core.record(device_event("device_added", &id, data))?;
        }
        let bare = DeviceId::new("bare").map_err(|why| format!("{why:?}"))?;
        core.record(device_event("tool_missing", &bare, json!({"tool": "zip"})))?;
        let page = pages(None)
            .page(&mut core, &Query::Devices)
            .map_err(|why| format!("{why:?}"))?;
        let Page::Devices(rows) = page else {
            return Err(format!("not the devices page: {page:?}").into());
        };
        let shown: Vec<_> = rows.into_iter().map(|row| (row.id, row.os_version)).collect();
        let row = |id: &str, version: &str| (id.to_string(), version.to_string());
        assert_eq!(shown, [row("bare", "1; install: zip"), row("full", "1")]);
        std::fs::remove_file(&path)?;
        Ok(())
    }
}
