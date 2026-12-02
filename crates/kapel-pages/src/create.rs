//! What a new project can be created with: connections, devices and systems to choose from (R-142).

use crate::connect::{connections, devices, systems};
use kapel_journal::Recorded;
use kapel_link::NewProjectChoices;

/// Connected connections, devices not withdrawn, systems not archived.
pub fn choices(events: &[Recorded]) -> NewProjectChoices {
    let systems = systems(events).unwrap_or_default();
    NewProjectChoices {
        connections: connections(events).into_iter().filter(|c| c.connected).collect(),
        devices: devices(events).into_iter().filter(|d| d.state != "retired").collect(),
        systems: systems.into_iter().filter(|s| !s.archived).map(|s| s.name).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use kapel_system::envlink::{LinkKind, link_event};
    use serde_json::{Value, json};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn put(core: &mut Core, kind: &str, device: Option<&str>, data: Value) -> R {
        let event = json!({"seq": 0, "kind": kind, "project": "k", "who": {"role": "center", "session": "s1"}, "device": device, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    #[test]
    fn choices_leave_out_what_cannot_be_used() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-create-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        for name in ["web", "old"] {
            let content = json!({"name": name, "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
                "watchers": [], "counters": [], "plan_template": "t", "package": package});
            put(
                &mut core,
                "system_created",
                None,
                json!({"system": name, "content": content}),
            )?;
        }
        put(&mut core, "system_archived", None, json!({"system": "old"}))?;
        put(&mut core, "device_confirmed", Some("d1"), json!({}))?;
        put(&mut core, "device_retired", Some("d2"), json!({}))?;
        core.record(link_event(LinkKind::Connected, "claude_code"))?;
        let chosen = choices(core.events_after(0));
        let names: Vec<&str> = chosen.connections.iter().map(|c| c.name.as_str()).collect();
        let ids: Vec<&str> = chosen.devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(
            (names, ids, chosen.systems),
            (["claude_code"].into(), ["d1"].into(), ["web".to_string()].into())
        );
        core.record(link_event(LinkKind::Disconnected, "claude_code"))?;
        let chosen = choices(core.events_after(0));
        assert_eq!(
            (chosen.connections.len(), chosen.devices.len(), chosen.systems),
            (0, 1, ["web".to_string()].into())
        );
        Ok(())
    }
}
