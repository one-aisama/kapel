//! What the core records about this machine at every start: the device, environments and default system.

use crate::wire_devices::local_device_added;
use crate::wire_register::default_package;
use kapel_core::core::Core;
use kapel_system::shipped::{DEFAULT_SYSTEM, created};
use kapel_system::system::System;
use kapel_wire::envlife::record_first_connections;
use kapel_wire::systemword::systems_from_journal;

/// Records what the journal still lacks of the local device, the first connected environments
/// and the default system (R-108, R-142, R-155); an archived default system counts as present.
pub fn prepare(core: &mut Core) -> Result<(), String> {
    local_device_added(core).map_err(|e| format!("the record of the local device: {e}"))?;
    record_first_connections(core).map_err(|e| format!("the record of the first connected environments: {e}"))?;
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("the systems of the journal: {e:?}"))?;
    if store.get(DEFAULT_SYSTEM).is_some() {
        return Ok(());
    }
    let system = System {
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
    };
    let record = created(system).map_err(|e| format!("the default system: {e:?}"))?;
    core.record(record.into_event(0, "kapel"))
        .map_err(|e| format!("the record of the default system: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_system::envlink::Environments;
    use kapel_system::feed::Harness;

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
}
