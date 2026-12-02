//! The local device joins the event journal as a device_added event (R-098).

use crate::localos::local_os;
use kapel_core::core::{Core, CoreError};
use kapel_device::DeviceId;
use kapel_gate::required::system_name;
use kapel_wire::device::device_event;
use serde_json::{Value, json};

/// MemTotal of /proc/meminfo in MiB; `None` where the file is absent or cannot be read.
fn memory_mib() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let total = text.lines().find_map(|line| line.strip_prefix("MemTotal:"))?;
    let kib: u64 = total.split_whitespace().next()?.parse().ok()?;
    Some(kib / 1024)
}

/// The data of the local `device_added` event: what can be read of this device now.
pub fn local_device_data() -> Value {
    let mut data = json!({"os": system_name(local_os())});
    if let Some(memory) = memory_mib() {
        data["memory_mib"] = json!(memory);
    }
    if let Ok(cores) = std::thread::available_parallelism() {
        data["cores"] = json!(cores.get());
    }
    data
}

/// Records `device_added` for the local device unless it is already added and not retired since;
/// an added event without the memory that can be read now is recorded anew. Tells whether it
/// recorded. A confirmation is the owner's word (R-062) and is not recorded here.
pub fn local_device_added(core: &mut Core) -> Result<bool, CoreError> {
    let id = DeviceId::new("local").map_err(|e| CoreError::JournalFault(e.to_string()))?;
    let events = core.events_after(0).iter().map(|r| r.event());
    let mut ours = events.filter(|e| e.device.as_deref() == Some(id.as_str()));
    let last = ours.rfind(|e| matches!(e.kind.as_str(), "device_added" | "device_retired"));
    let data = local_device_data();
    let readable = data.get("memory_mib").is_some();
    let known = |old: &Value| !readable || old.get("memory_mib").is_some();
    if last.is_some_and(|e| e.kind == "device_added" && e.data.as_ref().is_some_and(known)) {
        return Ok(false);
    }
    core.record(device_event("device_added", &id, data))?;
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

    #[test]
    fn an_old_event_without_memory_is_followed_by_one_new_event() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-devices-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let id = DeviceId::new("local").map_err(|e| format!("{e:?}"))?;
        core.record(device_event("device_added", &id, json!({"os": "linux"})))?;
        let calls = [local_device_added(&mut core)?, local_device_added(&mut core)?];
        let readable = std::path::Path::new("/proc/meminfo").exists();
        assert_eq!(calls, [readable, false]);
        let data = core.events_after(0).last().and_then(|r| r.event().data.as_ref());
        let memory = data.and_then(|d| d["memory_mib"].as_u64());
        assert_eq!(memory.is_some_and(|m| m > 1), readable);
        assert_eq!(data.is_some_and(|d| d["cores"].as_u64() >= Some(1)), readable);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_full_card_is_not_followed_by_another_event() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-devices-full-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let id = DeviceId::new("local").map_err(|e| format!("{e:?}"))?;
        let full = json!({"os": "linux", "os_version": "6.1", "memory_mib": 8000, "cores": 4});
        core.record(device_event("device_added", &id, full))?;
        assert!(!local_device_added(&mut core)?);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
