//! What the core records about this machine at every start: the device, environments and default system.

use crate::wire_devices::local_device_added;
use crate::wire_register::default_package;
use kapel_core::core::Core;
use kapel_system::shipped::{DEFAULT_SYSTEM, created};
use kapel_system::system::System;
use kapel_wire::envlife::record_first_connections;
use kapel_wire::systemupdate::update_or_offer;
use kapel_wire::systemword::systems_from_journal;

/// Records what the journal still lacks of the local device, the first connected environments
/// and the default system (R-108, R-142, R-155); an archived default system counts as present.
pub fn prepare(core: &mut Core) -> Result<(), String> {
    local_device_added(core).map_err(|e| format!("the record of the local device: {e}"))?;
    record_first_connections(core).map_err(|e| format!("the record of the first connected environments: {e}"))?;
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("the systems of the journal: {e:?}"))?;
    if let Some(entry) = store.get(DEFAULT_SYSTEM) {
        if !entry.is_archived() {
            // A refusal of the program must not stop the start.
            if let Err(text) = update_or_offer(core, &shipped_system()?) {
                eprintln!("the default system was not brought to the shipped one: {text}");
            }
        }
        return Ok(());
    }
    let system = shipped_system()?;
    let record = created(system).map_err(|e| format!("the default system: {e:?}"))?;
    core.record(record.into_event(0, "kapel"))
        .map_err(|e| format!("the record of the default system: {e}"))?;
    Ok(())
}

/// The default system of this build of Kapel.
fn shipped_system() -> Result<System, String> {
    Ok(System {
        name: DEFAULT_SYSTEM.into(),
        logic: "Work goes through the plan of the project, one finished unit at a time.".into(),
        steps: Vec::new(),
        rules: Vec::new(),
        utilities: Vec::new(),
        hooks: Vec::new(),
        watchers: Vec::new(),
        counters: Vec::new(),
        plan_template: "Each unit of the plan says what to build and how it is checked.".into(),
        package: default_package()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_env::package::Version;
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_system::envlink::Environments;
    use kapel_system::feed::Harness;
    use kapel_system::record::SystemEvent;
    use kapel_wire::inbox::waiting_from_events;
    use serde_json::json;

    #[test]
    fn two_calls_record_the_start_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-firststart", "twice")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        prepare(&mut core)?;
        let first = core.events_after(0).len();
        prepare(&mut core)?;
        let events = core.events_after(0);
        assert_eq!(events.len(), first);
        let devices = events.iter().filter(|r| r.event().kind == "device_added");
        assert_eq!(devices.count(), 1);
        let environments = Environments::from_events(events);
        for name in Harness::CONNECTABLE.map(Harness::name) {
            assert_eq!(environments.history_of(name).len(), 1, "{name}");
        }
        let store = systems_from_journal(events).map_err(|e| format!("{e:?}"))?;
        assert_eq!(store.names(), [DEFAULT_SYSTEM]);
        Ok(())
    }

    fn older_recorded(core: &mut Core) -> Result<System, Box<dyn std::error::Error>> {
        let mut older = shipped_system()?;
        older.package.elements.remove(0);
        older.package.version = Version(1);
        core.record(
            created(older.clone())
                .map_err(|e| format!("{e:?}"))?
                .into_event(0, "kapel"),
        )?;
        Ok(older)
    }

    #[test]
    fn an_older_default_system_follows_the_shipped_one_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-firststart", "follow")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        older_recorded(&mut core)?;
        prepare(&mut core)?;
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let entry = store.get(DEFAULT_SYSTEM).ok_or("no system")?;
        let shipped = shipped_system()?.package.elements;
        assert_eq!(entry.system().package.elements.len(), shipped.len());
        assert!(shipped.iter().all(|e| entry.system().package.elements.contains(e)));
        assert_eq!(entry.history().len(), 2);
        assert!(entry.history().iter().any(|r| r.session.starts_with("shipped-")));
        let before = core.events_after(0).len();
        prepare(&mut core)?;
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_system_changed_by_the_owner_is_offered_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-firststart", "owner")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let older = older_recorded(&mut core)?;
        let who = Who {
            role: Role::Center,
            session: Some("system-2".into()),
            env: None,
            model: None,
        };
        let mut mine = older.clone();
        mine.package.version = Version(2);
        let data = json!({"system": DEFAULT_SYSTEM, "why": "mine", "was": older, "became": mine});
        let event = SystemEvent {
            kind: "system_changed".into(),
            who,
            package_version: "2".into(),
            data,
        };
        core.record(event.into_event(0, "kapel"))?;
        prepare(&mut core)?;
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        prepare(&mut core)?;
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }
}
