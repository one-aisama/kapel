//! The owner's setting of how many runs a device is shown to have room for (R-120, R-099).

use crate::device::device_event;
use kapel_core::core::{Core, CoreError};
use kapel_device::DeviceId;
use kapel_journal::Recorded;
use kapel_model::Role;
use serde_json::json;

const PLACES_SET: &str = "device_places_set";

/// Why the places of a device were not set.
#[derive(Debug, thiserror::Error)]
pub enum DevicePlacesError {
    #[error("a device cannot have zero places")]
    ZeroPlaces,
    #[error("the device is unknown")]
    UnknownDevice,
    #[error("the device is withdrawn")]
    Withdrawn,
    #[error("the device already has this number of places")]
    Unchanged,
    #[error("{0}")]
    Core(#[from] CoreError),
}

/// R-120, R-099: the owner sets the places of a device that was added and is not withdrawn;
/// a device connected again after a withdrawal counts as added. A refusal writes nothing.
pub fn set_places(core: &mut Core, device: &DeviceId, places: u32) -> Result<(), DevicePlacesError> {
    if places == 0 {
        return Err(DevicePlacesError::ZeroPlaces);
    }
    let events = core.events_after(0);
    let own = events.iter().map(Recorded::event);
    let own = own.filter(|e| e.device.as_deref() == Some(device.as_str()));
    if !own.clone().any(|e| e.kind == "device_added") {
        return Err(DevicePlacesError::UnknownDevice);
    }
    let last = own
        .map(|e| e.kind.as_str())
        .rfind(|kind| matches!(*kind, "device_added" | "device_reconnected" | "device_retired"));
    if last == Some("device_retired") {
        return Err(DevicePlacesError::Withdrawn);
    }
    if places_set(events, device) == Some(places) {
        return Err(DevicePlacesError::Unchanged);
    }
    let mut event = device_event(PLACES_SET, device, json!({"places": places}));
    event.who.role = Role::Owner;
    core.record(event)?;
    Ok(())
}

/// The places the owner last set for the device; `None` when never set.
pub fn places_set(events: &[Recorded], device: &DeviceId) -> Option<u32> {
    let mut latest = events.iter().rev().map(Recorded::event);
    let event = latest
        .find(|e| e.kind == PLACES_SET && e.who.role == Role::Owner && e.device.as_deref() == Some(device.as_str()))?;
    let places = event.data.as_ref()?.get("places")?.as_u64()?;
    u32::try_from(places).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_journal::KAPEL_WIDE;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn id(s: &str) -> Result<DeviceId, Box<dyn std::error::Error>> {
        Ok(DeviceId::new(s).map_err(|e| e.to_string())?)
    }

    fn record(core: &mut Core, kind: &str, device: &DeviceId) -> Result<(), CoreError> {
        core.record(device_event(kind, device, json!({})))?;
        Ok(())
    }

    /// Sets the places and expects the named refusal with nothing written.
    fn refused(core: &mut Core, device: &DeviceId, places: u32, expected: &str) {
        let before = core.events_after(0).len();
        let got = format!("{:?}", set_places(core, device, places));
        assert_eq!(got, format!("Err({expected})"));
        assert_eq!(core.events_after(0).len(), before);
    }

    #[test]
    fn each_refusal_writes_nothing() -> R {
        let dir = TestDir::new("deviceplaces", "refused")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let (a, z) = (id("a")?, id("z")?);
        record(&mut core, "device_added", &a)?;
        record(&mut core, "device_confirmed", &z)?;
        refused(&mut core, &a, 0, "ZeroPlaces");
        refused(&mut core, &z, 2, "UnknownDevice");
        set_places(&mut core, &a, 2)?;
        refused(&mut core, &a, 2, "Unchanged");
        record(&mut core, "device_retired", &a)?;
        record(&mut core, "device_vanished", &a)?;
        refused(&mut core, &a, 3, "Withdrawn");
        for (back, places) in [("device_added", 3), ("device_reconnected", 4)] {
            record(&mut core, "device_retired", &a)?;
            record(&mut core, back, &a)?;
            set_places(&mut core, &a, places)?;
        }
        Ok(())
    }

    #[test]
    fn the_latest_owner_setting_of_the_device_survives_a_reopen() -> R {
        let dir = TestDir::new("deviceplaces", "fold")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let (a, b) = (id("a")?, id("b")?);
        record(&mut core, "device_added", &a)?;
        record(&mut core, "device_added", &b)?;
        assert_eq!(places_set(core.events_after(0), &a), None);
        set_places(&mut core, &a, 2)?;
        set_places(&mut core, &a, 5)?;
        let last = core.events_after(0).last().ok_or("no event")?.event();
        assert_eq!((last.kind.as_str(), last.project.as_str()), (PLACES_SET, KAPEL_WIDE));
        assert_eq!((last.who.role, last.device.as_deref()), (Role::Owner, Some("a")));
        assert_eq!(last.data, Some(json!({"places": 5})));
        set_places(&mut core, &b, 7)?;
        // Not the owner's word, so the fold passes over it.
        core.record(device_event(PLACES_SET, &a, json!({"places": 9})))?;
        drop(core);
        let reopened = Core::open(&path)?;
        assert_eq!(places_set(reopened.events_after(0), &a), Some(5));
        assert_eq!(places_set(reopened.events_after(0), &b), Some(7));
        Ok(())
    }
}
