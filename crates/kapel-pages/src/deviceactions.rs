//! The owner's withdraw, reconnect and places of a device, connect and disconnect of an environment (R-120, R-137, R-138).

use crate::live::Live;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_device::DeviceId;
use kapel_link::Done;
use kapel_runs::list::RunList;
use kapel_wire::device::{ReconnectError, rebuild_pool, reconnect_device};
use kapel_wire::deviceplaces::{DevicePlacesError, set_places};
use kapel_wire::devicewithdraw::{DeviceWithdrawError, withdraw_device};
use kapel_wire::envjournal::disconnect_from_journal;
use kapel_wire::envlife::{EnvLifeError, connect_environment};

/// The answer naming the last journal event of `kind` (of `device`, when given).
fn done(core: &Core, kind: &str, device: Option<&str>) -> Done {
    let events = core.events_after(0).iter().map(|r| r.event());
    let mut seq = events.filter(|e| e.kind == kind && (device.is_none() || e.device.as_deref() == device));
    Done {
        seq: seq.next_back().map(|e| e.seq),
    }
}

fn device_id(device: &str) -> Result<DeviceId, Refusal> {
    DeviceId::new(device).map_err(|e| Refusal::Refused(e.to_string()))
}

/// Withdraws the device; runs waiting for it lose the pin.
pub fn withdraw(core: &mut Core, list: &mut RunList, live: &mut dyn Live, device: &str) -> Result<Done, Refusal> {
    let id = device_id(device)?;
    let mut pool = rebuild_pool(&live.device_cards(core.events_after(0)), core.events_after(0));
    let known = core
        .events_after(0)
        .iter()
        .any(|r| r.event().device.as_deref() == Some(device));
    if known && pool.state(&id).is_none() {
        return Err(Refusal::Unavailable("no card of this device".to_string()));
    }
    withdraw_device(core, &mut pool, list, &id).map_err(|e| match e {
        DeviceWithdrawError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => Refusal::Refused(other.to_string()),
    })?;
    Ok(done(core, "device_retired", Some(device)))
}

/// Connects a withdrawn device again; `now_ms` is the time in milliseconds.
pub fn reconnect(core: &mut Core, live: &mut dyn Live, device: &str, now_ms: u64) -> Result<Done, Refusal> {
    let id = device_id(device)?;
    let cards = live.device_cards(core.events_after(0));
    let card = cards.iter().find(|c| c.id == id).cloned();
    let card = card.ok_or_else(|| Refusal::Unavailable("no card of this device".to_string()))?;
    let mut pool = rebuild_pool(&cards, core.events_after(0));
    reconnect_device(core, &mut pool, card, now_ms / 1000).map_err(|e| match e {
        ReconnectError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => Refusal::Refused(other.to_string()),
    })?;
    Ok(done(core, "device_reconnected", Some(device)))
}

/// Sets how many runs the device is shown to have room for.
pub fn places(core: &mut Core, device: &str, places: u32) -> Result<Done, Refusal> {
    let id = device_id(device)?;
    set_places(core, &id, places).map_err(|e| match e {
        DevicePlacesError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => Refusal::Refused(other.to_string()),
    })?;
    Ok(done(core, "device_places_set", Some(device)))
}

fn env_refusal(error: EnvLifeError) -> Refusal {
    match error {
        EnvLifeError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => Refusal::Refused(other.to_string()),
    }
}

/// Connects the environment after the live side checked the local device again.
pub fn connect_env(core: &mut Core, live: &mut impl Live, name: &str) -> Result<Done, Refusal> {
    live.recheck_local(core);
    connect_environment(core, name).map_err(env_refusal)?;
    Ok(done(core, "environment_connected", None))
}

/// Disconnects the environment unless a session or a project role holds it.
pub fn disconnect_env(core: &mut Core, name: &str) -> Result<Done, Refusal> {
    disconnect_from_journal(core, name).map_err(env_refusal)?;
    Ok(done(core, "environment_disconnected", None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_device::{DeviceCard, parse_devices};
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Recorded, Who};
    use kapel_model::Role;
    use kapel_project::card::ProjectKind;
    use kapel_project::registry::{register_next, registration_event};
    use kapel_wire::device::device_event;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    struct Cards(Vec<DeviceCard>);

    impl Live for Cards {
        fn device_cards(&mut self, _events: &[Recorded]) -> Vec<DeviceCard> {
            self.0.clone()
        }
    }

    fn core_in(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-da-{}-{name}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let core = Core::open(&dir.0.join("j.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn a_confirmed_device_is_withdrawn_and_reconnected() -> R {
        let (_dir, mut core) = core_in("device")?;
        let text = "[[device]]\nid = \"a\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\nenv_version = \"1\"\n\
                    projects = [\"p\"]\nkind = \"own\"\n[device.processor]\ncores = 2\nmodel = \"x\"\n\
                    [device.programs]\ngit = \"2\"\n";
        let mut live = Cards(parse_devices(text).map_err(|e| e.to_string())?);
        for kind in ["device_added", "device_confirmed"] {
            core.record(device_event(kind, &live.0[0].id, json!({})))?;
        }
        let mut list = RunList::default();
        let gone = withdraw(&mut core, &mut list, &mut live, "a").map_err(|e| format!("{e:?}"))?;
        let back = reconnect(&mut core, &mut live, "a", 5000).map_err(|e| format!("{e:?}"))?;
        assert!(gone.seq.is_some() && back.seq > gone.seq);
        let unknown = withdraw(&mut core, &mut list, &mut live, "zzz");
        assert!(matches!(unknown, Err(Refusal::Refused(_))), "{unknown:?}");
        Ok(())
    }

    #[test]
    fn an_environment_used_by_a_project_role_stays_connected() -> R {
        let (_dir, mut core) = core_in("env")?;
        let package = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        let reg = register_next(&[], "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        core.record(registration_event(&reg, owner)?)?;
        let first = connect_env(&mut core, &mut Cards(vec![]), "claude_code").map_err(|e| format!("{e:?}"))?;
        assert!(first.seq.is_some());
        let refused = disconnect_env(&mut core, "claude_code");
        assert!(
            matches!(&refused, Err(Refusal::Refused(t)) if t.contains("project p")),
            "{refused:?}"
        );
        Ok(())
    }
}
