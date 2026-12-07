//! A handed-in unit waiting for a required system that no fleet device has asks the owner once (R-133, R-068).

use crate::recover::program_event;
use kapel_core::core::{Core, CoreError};
use kapel_device::card::Os;
use kapel_device::waitreason::WaitReason;
use kapel_gate::required::system_name;
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_word::{InboxItem, InboxKind};
use serde_json::json;

fn item_id(project: &str, unit: &str, system: Os) -> String {
    format!("device-for-system-{project}-{unit}-{}", system_name(system))
}

pub(crate) fn is_waiting(core: &Core, id: &str) -> bool {
    waiting_from_events(core.events_after(0))
        .iter()
        .any(|item| item.id == id)
}

/// Journals the wait and the inbox item for the missing device, both once while the item waits.
pub(crate) fn ask_for_system(core: &mut Core, project: &str, unit: &str, system: Os) -> Result<(), CoreError> {
    let id = item_id(project, unit, system);
    if is_waiting(core, &id) {
        return Ok(());
    }
    let name = system_name(system);
    let title = format!("A device with system {name} is needed for unit {unit}");
    let item = InboxItem::new(&id, project, InboxKind::DeviceNeeded, &title, unit)
        .map_err(|error| CoreError::JournalFault(format!("{error:?}")))?;
    let mut event = program_event(project, "run_waits", Some(unit));
    event.data = Some(json!({"reason": WaitReason::NoDevice.label(), "system": name}));
    core.record(event)?;
    record_item(core, &item)
}

/// Withdraws the item once the wait for the system is over; does nothing if no item waits.
pub(crate) fn withdraw_system_wait(core: &mut Core, project: &str, unit: &str, system: Os) -> Result<(), CoreError> {
    let id = item_id(project, unit, system);
    if !is_waiting(core, &id) {
        return Ok(());
    }
    record_withdrawal(core, project, &id, "the wait for the system is over")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn count(core: &Core, kind: &str) -> usize {
        core.events_after(0).iter().filter(|r| r.event().kind == kind).count()
    }

    #[test]
    fn repeated_calls_leave_one_event_and_one_item_also_after_a_restart() -> R {
        let dir = TestDir::new("kapel-systemwait", "once")?;
        let path = dir.join("journal.jsonl");
        let mut core = Core::open(&path)?;
        for _ in 0..3 {
            ask_for_system(&mut core, "p", "U-1", Os::Windows)?;
        }
        drop(core);
        let mut core = Core::open(&path)?;
        ask_for_system(&mut core, "p", "U-1", Os::Windows)?;
        assert_eq!((count(&core, "run_waits"), count(&core, "inbox_item_added")), (1, 1));
        let items = waiting_from_events(core.events_after(0));
        assert_eq!((items.len(), items[0].kind.as_str()), (1, "device_needed"));
        assert!(items[0].title.contains("windows"));
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let wait = events.find(|e| e.kind == "run_waits").ok_or("no wait")?;
        assert_eq!((wait.project.as_str(), wait.unit.as_deref()), ("p", Some("U-1")));
        assert_eq!(wait.data, Some(json!({"reason": "no device", "system": "windows"})));
        Ok(())
    }

    #[test]
    fn after_the_withdrawal_a_new_wait_records_again() -> R {
        let dir = TestDir::new("kapel-systemwait", "again")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        ask_for_system(&mut core, "p", "U-1", Os::Windows)?;
        for _ in 0..2 {
            withdraw_system_wait(&mut core, "p", "U-1", Os::Windows)?;
        }
        assert_eq!(count(&core, "inbox_item_withdrawn"), 1);
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        ask_for_system(&mut core, "p", "U-1", Os::Windows)?;
        assert_eq!((count(&core, "run_waits"), count(&core, "inbox_item_added")), (2, 2));
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }
}
