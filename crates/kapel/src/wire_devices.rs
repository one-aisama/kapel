//! The local device joins the event journal as a device_added event (R-098).

use crate::localos::local_os;
use kapel_core::core::{Core, CoreError};
use kapel_device::DeviceId;
use kapel_gate::required::system_name;
use kapel_wire::device::device_event;
use serde_json::json;

/// Records `device_added` for the local device unless it is already added and not retired since;
/// tells whether it recorded. A confirmation is the owner's word (R-062) and is not recorded here.
pub fn local_device_added(core: &mut Core) -> Result<bool, CoreError> {
    let id = DeviceId::new("local").map_err(|e| CoreError::JournalFault(e.to_string()))?;
    let events = core.events_after(0).iter().map(|r| r.event());
    let ours = events.filter(|e| e.device.as_deref() == Some(id.as_str()));
    let last = ours
        .filter(|e| matches!(e.kind.as_str(), "device_added" | "device_retired"))
        .next_back();
    if last.is_some_and(|e| e.kind == "device_added") {
        return Ok(false);
    }
    core.record(device_event(
        "device_added",
        &id,
        json!({"os": system_name(local_os())}),
    ))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_calls_record_one_event() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-devices-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let calls = [local_device_added(&mut core)?, local_device_added(&mut core)?];
        let id = DeviceId::new("local").map_err(|e| format!("{e:?}"))?;
        core.record(device_event("device_retired", &id, json!({})))?;
        let again = local_device_added(&mut core)?;
        let added = core.events_after(0).iter().filter(|r| r.event().kind == "device_added");
        let os = added
            .clone()
            .next()
            .and_then(|r| r.event().data.as_ref()?["os"].as_str());
        assert_eq!((calls, again), ([true, false], true));
        assert_eq!((added.count(), os), (2, Some(system_name(local_os()))));
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
