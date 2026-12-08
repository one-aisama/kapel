//! The fleet of a project: its connected ssh devices and their sign of life (R-060, R-061, R-063).

use std::collections::BTreeMap;
use std::sync::Arc;

use kapel_device::parse_ssh_devices;
use kapel_journal::Recorded;

use crate::devbeat::{Alive, LocalAlive, Probe, SshAlive};
use crate::devcard::cards_from_events;
use crate::remoteclone::RemoteRepo;

/// Whether the journal has a `device_added` of the device with no later `device_retired`.
fn connected(events: &[Recorded], device: &str) -> bool {
    events
        .iter()
        .map(Recorded::event)
        .filter(|event| event.device.as_deref() == Some(device))
        .fold(false, |connected, event| match event.kind.as_str() {
            "device_added" => true,
            "device_retired" => false,
            _ => connected,
        })
}

/// The ssh devices of the local config that admit `project` and that the owner connected, by id.
/// Nothing is probed or started: the system of a device comes from its card in the journal.
pub fn fleet(
    config_text: &str,
    events: &[Recorded],
    project: &str,
) -> Result<BTreeMap<String, Arc<RemoteRepo>>, String> {
    let devices = parse_ssh_devices(config_text).map_err(|error| error.to_string())?;
    let cards = cards_from_events(events, project);
    Ok(devices
        .into_iter()
        .filter(|device| device.projects.iter().any(|admitted| admitted == project))
        .filter(|device| connected(events, device.id.as_str()))
        .filter_map(|device| {
            let os = cards.iter().find(|card| card.id == device.id)?.os;
            let id = device.id.as_str().to_string();
            let project = project.to_string();
            Some((id, Arc::new(RemoteRepo { device, os, project })))
        })
        .collect())
}

/// The sign of life of a fleet: the local device is alive, any other is probed over ssh.
pub struct FleetAlive {
    pub ssh: SshAlive,
}

impl Alive for FleetAlive {
    fn alive(&mut self, device: &str) -> bool {
        if device == "local" {
            LocalAlive.alive(device)
        } else {
            self.ssh.alive(device)
        }
    }

    fn job(&mut self, device: &str) -> Option<Probe> {
        if device == "local" { None } else { self.ssh.job(device) }
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::remoteclone::tests::Fixture;
    use kapel_core::core::Core;
    use kapel_device::{DeviceId, Os};
    use kapel_wire::device::device_event;
    use serde_json::json;

    /// A stand-in ssh answering the probe like a Linux device.
    const LINUX: &str = r#"for last; do :; done
case "$last" in
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo 'claude_version=2.1.0 (Claude Code)';;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
esac"#;

    fn table(id: &str, project: &str) -> String {
        format!(
            "[[ssh_device]]\nid = '{id}'\nuser = 'builder'\naddress = 'host.example'\nkey = '/k/test-key'\n\
             root = '/work'\nprojects = ['{project}']\nenv_version = '0.1'\n"
        )
    }

    #[test]
    fn only_connected_admitted_and_not_retired_devices_are_in_the_fleet() -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("fleet", LINUX);
        let mut core = Core::open(&fixture.0.join("j.jsonl"))?;
        let card = json!({"os": "windows", "os_version": "11", "memory_mib": 4096, "cores": 8,
            "cpu_model": "cpu-x", "programs": {}, "env_version": "0.1", "projects": ["proj-a"], "kind": "own"});
        for (kind, device) in [
            ("device_added", "good"),
            ("device_added", "closed"),
            ("device_added", "gone"),
            ("device_retired", "gone"),
            ("device_added", "back"),
            ("device_retired", "back"),
            ("device_added", "back"),
        ] {
            let id = DeviceId::new(device).map_err(|error| format!("{error:?}"))?;
            core.record(device_event(kind, &id, card.clone()))?;
        }
        let config: String =
            ["good", "gone", "back", "never"].map(|id| table(id, "proj-a")).concat() + &table("closed", "proj-b");
        let found = fleet(&config, core.events_after(0), "proj-a")?;
        assert_eq!(found.keys().collect::<Vec<_>>(), ["back", "good"]);
        let good = found.get("good").ok_or("no device")?;
        assert_eq!((good.os, good.project.as_str()), (Os::Windows, "proj-a"));
        Ok(())
    }

    #[test]
    fn the_local_device_is_alive_and_another_one_only_when_ssh_answers() {
        let fixture = Fixture::new("fleetalive", LINUX);
        let devices = vec![fixture.remote().device].into();
        let mut alive = FleetAlive {
            ssh: SshAlive { devices },
        };
        assert!(alive.alive("local"));
        assert!(alive.alive("dev-a"));
        assert!(!alive.alive("unknown"));
    }
}
