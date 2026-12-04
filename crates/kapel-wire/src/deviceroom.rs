//! Whether the journal shows that a device has room for a unit's run (R-064, R-067, R-115, R-120).

use crate::deviceplaces::places_set;
use kapel_device::DeviceId;
use kapel_journal::Recorded;
use kapel_metrics::kind::{RUN_QUEUED, RUN_RETURNED};

/// R-067, R-120: the owner's setting, else the cores of the latest `device_added` of the device that records
/// them; `None`, meaning no limit, when there is neither or the number is zero.
pub fn places(events: &[Recorded], device: &DeviceId) -> Option<u32> {
    let cores = || {
        let mut latest = events.iter().rev().map(Recorded::event);
        latest.find_map(|e| {
            let ours = e.kind == "device_added" && e.device.as_deref() == Some(device.as_str());
            let cores = e.data.as_ref().filter(|_| ours)?.get("cores")?.as_u64()?;
            u32::try_from(cores).ok()
        })
    };
    places_set(events, device).or_else(cores).filter(|&places| places > 0)
}

/// R-067: the runs of all projects started on the device and neither finished nor returned since.
pub fn running_runs(events: &[Recorded], device: &DeviceId) -> usize {
    let spans = kapel_metrics::run_spans(events).into_iter();
    spans
        .filter(|s| s.device == device.as_str() && s.finished_ms.is_none())
        .count()
}

/// R-064, R-115: a run of the unit was returned from the device and the device was not confirmed since.
pub fn came_back_from(events: &[Recorded], project: &str, unit: &str, device: &DeviceId) -> bool {
    let mut queued = Vec::new();
    let mut came_back = false;
    for event in events.iter().map(Recorded::event) {
        let ours = event.device.as_deref() == Some(device.as_str());
        match event.kind.as_str() {
            RUN_QUEUED if event.project == project && event.unit.as_deref() == Some(unit) => {
                queued.extend(event.run.as_deref().and_then(|run| run.parse::<u64>().ok()));
            }
            RUN_RETURNED if ours => {
                let run = event.data.as_ref().and_then(|data| data.get("run")?.as_u64());
                came_back |= run.is_some_and(|run| queued.contains(&run));
            }
            "device_confirmed" if ours => came_back = false,
            _ => {}
        }
    }
    came_back
}

/// R-064, R-067: the unit's run did not come back from the device and the device runs fewer runs than its places.
pub fn has_room(events: &[Recorded], project: &str, unit: &str, device: &DeviceId) -> bool {
    !came_back_from(events, project, unit, device)
        && places(events, device).is_none_or(|places| running_runs(events, device) < places as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::device_event;
    use crate::deviceplaces::set_places;
    use crate::runevents::{record_run_finished, record_run_queued, record_run_started};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::RunOutcome;
    use kapel_runs::run::RunId;
    use serde_json::{Value, json};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn setup(name: &str) -> Result<(TestDir, Core, DeviceId, DeviceId), Box<dyn std::error::Error>> {
        let dir = TestDir::new("deviceroom", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        let id = |s| DeviceId::new(s).map_err(|e| e.to_string());
        Ok((dir, core, id("a")?, id("b")?))
    }

    fn record(core: &mut Core, kind: &str, device: &DeviceId, data: Value) -> R {
        core.record(device_event(kind, device, data))?;
        Ok(())
    }

    #[test]
    fn places_are_the_owners_setting_or_the_recorded_cores() -> R {
        let (_dir, mut core, a, b) = setup("places")?;
        record(&mut core, "device_added", &a, json!({}))?;
        assert_eq!(places(core.events_after(0), &a), None);
        record(&mut core, "device_added", &a, json!({"cores": 8}))?;
        record(&mut core, "device_added", &a, json!({"cores": 4}))?;
        record(&mut core, "device_added", &a, json!({"os": "linux"}))?;
        record(&mut core, "device_added", &b, json!({"cores": 0}))?;
        assert_eq!(places(core.events_after(0), &a), Some(4));
        assert_eq!(places(core.events_after(0), &b), None);
        set_places(&mut core, &a, 2)?;
        assert_eq!(places(core.events_after(0), &a), Some(2));
        Ok(())
    }

    #[test]
    fn running_runs_end_by_a_finish_or_a_return() -> R {
        let (_dir, mut core, a, b) = setup("running")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "a")?;
        record_run_started(&mut core, "q", RunId(2), "U-1", "a")?;
        record_run_started(&mut core, "p", RunId(3), "U-2", "a")?;
        record_run_started(&mut core, "p", RunId(4), "U-3", "b")?;
        assert_eq!(running_runs(core.events_after(0), &a), 3);
        record_run_finished(&mut core, "p", RunId(1), "U-1", Some("a"), RunOutcome::Green)?;
        record(&mut core, RUN_RETURNED, &a, json!({"run": 2}))?;
        assert_eq!(running_runs(core.events_after(0), &a), 1);
        assert_eq!(running_runs(core.events_after(0), &b), 1);
        Ok(())
    }

    #[test]
    fn a_returned_run_keeps_the_unit_away_until_the_device_is_confirmed() -> R {
        let (_dir, mut core, a, b) = setup("back")?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record(&mut core, RUN_RETURNED, &a, json!({"run": 1}))?;
        record(&mut core, "device_confirmed", &b, json!({}))?;
        let events = core.events_after(0);
        assert!(came_back_from(events, "p", "U-1", &a));
        assert!(!came_back_from(events, "p", "U-1", &b));
        assert!(!came_back_from(events, "p", "U-2", &a));
        assert!(!came_back_from(events, "q", "U-1", &a));
        record(&mut core, "device_confirmed", &a, json!({}))?;
        assert!(!came_back_from(core.events_after(0), "p", "U-1", &a));
        Ok(())
    }

    #[test]
    fn room_needs_a_free_place_and_no_returned_run() -> R {
        let (_dir, mut core, a, _b) = setup("room")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "a")?;
        assert!(has_room(core.events_after(0), "p", "U-2", &a));
        record(&mut core, "device_added", &a, json!({"cores": 2}))?;
        assert!(has_room(core.events_after(0), "p", "U-2", &a));
        record_run_started(&mut core, "q", RunId(2), "U-1", "a")?;
        assert!(!has_room(core.events_after(0), "p", "U-2", &a));
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record(&mut core, RUN_RETURNED, &a, json!({"run": 1}))?;
        assert!(has_room(core.events_after(0), "p", "U-2", &a));
        assert!(!has_room(core.events_after(0), "p", "U-1", &a));
        Ok(())
    }
}
