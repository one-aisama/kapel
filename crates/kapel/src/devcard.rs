//! Device cards rebuilt from the `device_added` events of the journal (R-060, R-061, R-073).

use kapel_device::DeviceCard;
use kapel_device::fit::admits;
use kapel_env::toolneed::{install_note, tools_to_install};
use kapel_journal::Recorded;
use serde_json::{Value, json};

/// The card one `device_added` event describes; `None` when its data cannot be read.
fn card_of(device: &str, data: &Value, project: &str) -> Option<DeviceCard> {
    // The short form of the local event has no `os_version`; memory and cores may be absent from it.
    let card = if device == "local" && data.get("os_version").is_none() {
        let or_one = |key: &str| data.get(key).cloned().unwrap_or_else(|| json!(1));
        json!({
            "id": device, "os": data.get("os")?, "os_version": "local", "memory_mib": or_one("memory_mib"),
            "processor": {"cores": or_one("cores"), "model": "local"}, "programs": {},
            "env_version": "local", "projects": [project], "kind": "own",
        })
    } else {
        json!({
            "id": device, "os": data.get("os")?, "os_version": data.get("os_version")?,
            "memory_mib": data.get("memory_mib")?,
            "processor": {"cores": data.get("cores")?, "model": data.get("cpu_model")?},
            "programs": data.get("programs")?, "env_version": data.get("env_version")?,
            "projects": data.get("projects")?, "kind": data.get("kind")?,
        })
    };
    serde_json::from_value(card).ok()
}

/// R-060: the local device admits every project that asks for it, whatever project's check was recorded last.
pub fn admit_to_local(card: &mut DeviceCard, project: &str) {
    if card.id.as_str() == "local" && !project.is_empty() && !admits(card, project) {
        card.projects.push(project.to_owned());
    }
}

/// One card per device with a `device_added` event; the latest readable event of a device wins.
pub fn cards_from_events(events: &[Recorded], project: &str) -> Vec<DeviceCard> {
    let mut cards: Vec<DeviceCard> = Vec::new();
    for rec in events {
        let event = rec.event();
        let (Some(device), Some(data)) = (event.device.as_deref(), event.data.as_ref()) else {
            continue;
        };
        if event.kind != "device_added" {
            continue;
        }
        let Some(mut card) = card_of(device, data, project) else {
            continue;
        };
        admit_to_local(&mut card, project);
        match cards.iter_mut().find(|old| old.id == card.id) {
            Some(old) => *old = card,
            None => cards.push(card),
        }
    }
    cards
}

/// The `install:` line of a card: the tools of the `tool_missing` events that its programs lack.
pub fn install_line(events: &[Recorded], card: &DeviceCard) -> Option<String> {
    let mut named: Vec<String> = Vec::new();
    let missing = events.iter().map(Recorded::event).filter(|e| e.kind == "tool_missing");
    for data in missing.filter_map(|e| e.data.as_ref()) {
        // A gate run records one `tool`, a device check a list of `tools`.
        let listed = data["tools"].as_array().into_iter().flatten();
        let tools = listed.chain(data.get("tool")).filter_map(Value::as_str);
        named.extend(tools.map(str::to_owned));
    }
    install_note(&tools_to_install(&named, &card.programs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use kapel_device::{DeviceId, Kind, Os};
    use kapel_wire::device::device_event;

    fn cards(adds: &[(&str, Value)]) -> Result<Vec<DeviceCard>, Box<dyn std::error::Error>> {
        let name = format!("kapel-devcard-{}-{:?}", std::process::id(), std::thread::current().id());
        let dir = std::env::temp_dir().join(name.replace(['(', ')'], ""));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        for (device, data) in adds {
            let id = DeviceId::new(*device).map_err(|e| format!("{e:?}"))?;
            core.record(device_event("device_added", &id, data.clone()))?;
        }
        let found = cards_from_events(core.events_after(0), "proj");
        std::fs::remove_dir_all(&dir)?;
        Ok(found)
    }

    fn remote(memory: u64, kind: &str) -> Value {
        json!({"os": "windows", "os_version": "11", "memory_mib": memory, "cores": 8, "cpu_model": "cpu-x",
            "programs": {"git": "2.4"}, "env_version": "1.2", "projects": ["a", "b"], "kind": kind})
    }

    #[test]
    fn a_remote_event_gives_a_full_cloud_card() -> Result<(), Box<dyn std::error::Error>> {
        let found = cards(&[("dev", remote(4096, "cloud"))])?;
        let card = found.first().ok_or("no card")?;
        assert_eq!((card.os, card.kind, card.memory_mib), (Os::Windows, Kind::Cloud, 4096));
        assert_eq!((card.processor.cores, card.processor.model.as_str()), (8, "cpu-x"));
        assert_eq!((card.os_version.as_str(), card.env_version.as_str()), ("11", "1.2"));
        assert_eq!((card.programs.len(), card.projects.len()), (1, 2));
        Ok(())
    }

    #[test]
    fn the_local_event_gives_the_local_card() -> Result<(), Box<dyn std::error::Error>> {
        let found = cards(&[("local", json!({"os": "linux"}))])?;
        let card = found.first().ok_or("no card")?;
        assert_eq!((card.os, card.kind, card.memory_mib), (Os::Linux, Kind::Own, 1));
        assert_eq!(
            (card.os_version.as_str(), card.env_version.as_str()),
            ("local", "local")
        );
        assert_eq!(
            (card.processor.cores, card.programs.len(), card.projects.clone()),
            (1, 0, vec!["proj".to_string()])
        );
        Ok(())
    }

    #[test]
    fn the_local_card_shows_the_recorded_memory_and_cores() -> Result<(), Box<dyn std::error::Error>> {
        let found = cards(&[("local", json!({"os": "linux", "memory_mib": 4096, "cores": 8}))])?;
        let card = found.first().ok_or("no card")?;
        assert_eq!((card.memory_mib, card.processor.cores), (4096, 8));
        Ok(())
    }

    #[test]
    fn a_full_local_event_is_read_like_any_other() -> Result<(), Box<dyn std::error::Error>> {
        let found = cards(&[("local", remote(4096, "own"))])?;
        let card = found.first().ok_or("no card")?;
        assert_eq!(
            (card.os_version.as_str(), card.processor.model.as_str()),
            ("11", "cpu-x")
        );
        Ok(())
    }

    #[test]
    fn only_the_local_card_of_another_projects_check_admits_the_asking_project()
    -> Result<(), Box<dyn std::error::Error>> {
        let found = cards(&[("local", remote(4096, "own")), ("dev", remote(1000, "own"))])?;
        let admitted: Vec<_> = found.iter().map(|c| admits(c, "proj")).collect();
        assert_eq!(admitted, [true, false]);
        Ok(())
    }

    #[test]
    fn a_second_event_replaces_the_first() -> Result<(), Box<dyn std::error::Error>> {
        let found = cards(&[("dev", remote(1000, "own")), ("dev", remote(2000, "own"))])?;
        assert_eq!(found.iter().map(|c| c.memory_mib).collect::<Vec<_>>(), [2000]);
        Ok(())
    }

    #[test]
    fn a_broken_event_is_skipped() -> Result<(), Box<dyn std::error::Error>> {
        let found = cards(&[("bad", json!({"os": "linux"})), ("dev", remote(1000, "own"))])?;
        assert_eq!(found.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["dev"]);
        Ok(())
    }

    #[test]
    fn the_install_line_names_only_the_tools_the_card_lacks() -> Result<(), Box<dyn std::error::Error>> {
        let found = cards(&[("dev", remote(1000, "own"))])?;
        let card = found.first().ok_or("no card")?;
        let dir = std::env::temp_dir().join(format!("kapel-devcard-install-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        core.record(device_event("tool_missing", &card.id, json!({"tool": "git"})))?;
        assert_eq!(install_line(core.events_after(0), card), None);
        core.record(device_event("tool_missing", &card.id, json!({"tool": "zip"})))?;
        assert_eq!(
            install_line(core.events_after(0), card).as_deref(),
            Some("install: zip")
        );
        core.record(device_event(
            "tool_missing",
            &card.id,
            json!({"tools": ["curl", "git"]}),
        ))?;
        assert_eq!(
            install_line(core.events_after(0), card).as_deref(),
            Some("install: curl, zip")
        );
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
