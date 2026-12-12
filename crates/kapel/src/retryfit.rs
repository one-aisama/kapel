//! The device of a further try, skipping devices of the pool that are busy now (R-067, R-064).

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError};
use std::time::Instant;

use kapel_device::Os;
use kapel_runs::device::{Fit, fit};
use kapel_runs::run::Requirements;

use crate::placer::Placer;
use crate::remoteclone::RemoteRepo;
use crate::retryplace::{device_name, place};

impl Placer {
    /// R-067: whether the named device of the offer fits `needs` now; a device with no view is an unknown
    /// fact and passes.
    pub(crate) fn fits_device(&self, name: &str, needs: &Requirements) -> bool {
        let offer = self.offer();
        let view = offer.views.iter().find(|view| view.name == name);
        view.is_none_or(|view| fit(needs, view, offer.min_free_cpu) == Fit::Fits)
    }
}

/// The device of try number `attempt` as [`place`] gives it, but a device that does not fit now goes
/// to the next try number of the rotation; this device (`None`) fits. When none of the rotation fits,
/// the plain answer stays, a retry must go somewhere.
pub fn place_fit(
    fleet: &BTreeMap<String, Arc<RemoteRepo>>,
    local: Os,
    attempt: u64,
    capacity: Option<&Placer>,
    needs: &Requirements,
) -> Option<Arc<RemoteRepo>> {
    let plain = place(fleet, local, attempt);
    let turns = fleet.values().filter(|remote| remote.os == local).count() as u64 + 1;
    let fitting: Vec<_> = (attempt..attempt.saturating_add(turns))
        .map(|number| place(fleet, local, number))
        .filter(|device| {
            let fits = |placer: &Placer, remote: &Arc<RemoteRepo>| placer.fits_device(remote.device.id.as_str(), needs);
            capacity.is_none_or(|placer| device.as_ref().is_none_or(|remote| fits(placer, remote)))
        })
        .collect();
    let now = Instant::now();
    let seen = crate::busyseen::seen().lock().unwrap_or_else(PoisonError::into_inner);
    let calm = fitting
        .iter()
        .find(|device| !seen.recent(device_name(device.as_deref()), now));
    calm.or(fitting.first()).cloned().unwrap_or(plain)
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use crate::placer::Offer;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use kapel_device::DeviceId;
    use kapel_runs::device::DeviceView;
    use kapel_runs::run::Os as RunOs;

    fn view(name: &str, free_cpu_percent: u8) -> DeviceView {
        DeviceView {
            name: name.to_owned(),
            os: RunOs::Linux,
            programs: Default::default(),
            total_memory_mb: 1024,
            free_memory_mb: 1024,
            free_cpu_percent,
        }
    }

    fn picked(fleet: &BTreeMap<String, Arc<RemoteRepo>>, attempt: u64, placer: Option<&Placer>) -> Option<String> {
        let found = place_fit(fleet, Os::Linux, attempt, placer, &Requirements::default());
        found.map(|remote| remote.device.id.as_str().to_owned())
    }

    #[test]
    fn a_busy_device_is_skipped_a_free_one_is_taken_and_no_capacity_keeps_the_rotation()
    -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("retryfit", LOCAL_SH);
        let mut fleet = BTreeMap::new();
        for id in ["b", "c"] {
            let mut remote = fixture.remote();
            remote.device.id = DeviceId::new(id).map_err(|error| format!("{error:?}"))?;
            fleet.insert(id.to_owned(), Arc::new(remote));
        }
        let placer = Placer::default();
        let offer = |busy: &[&str]| Offer {
            views: ["b", "c"]
                .map(|name| view(name, if busy.contains(&name) { 5 } else { 80 }))
                .into(),
            min_free_cpu: 10,
            ..Offer::default()
        };
        placer.publish(offer(&[]));
        assert_eq!(picked(&fleet, 1, Some(&placer)).as_deref(), Some("b"));
        placer.publish(offer(&["b"]));
        assert_eq!(picked(&fleet, 1, Some(&placer)).as_deref(), Some("c"));
        assert_eq!(picked(&fleet, 1, None).as_deref(), Some("b"));
        // The turn past the last device is this device, which fits.
        placer.publish(offer(&["b", "c"]));
        assert_eq!(picked(&fleet, 1, Some(&placer)), None);
        assert_eq!(picked(&fleet, 0, Some(&placer)), None);
        // A device without a view passes.
        placer.publish(Offer::default());
        assert_eq!(picked(&fleet, 2, Some(&placer)).as_deref(), Some("c"));
        Ok(())
    }

    #[test]
    fn this_device_remembered_busy_goes_to_the_fleet_device_and_both_remembered_go_to_the_first_fitting()
    -> Result<(), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("retryfit-busy", LOCAL_SH);
        let mut remote = fixture.remote();
        remote.device.id = DeviceId::new("b").map_err(|error| format!("{error:?}"))?;
        let fleet = BTreeMap::from([("b".to_owned(), Arc::new(remote))]);
        let placer = Placer::default();
        placer.publish(Offer {
            views: [view("b", 80)].into(),
            min_free_cpu: 10,
            ..Offer::default()
        });
        assert_eq!(picked(&fleet, 2, Some(&placer)), None);
        crate::busyseen::note_now("local", 300);
        assert_eq!(picked(&fleet, 2, Some(&placer)).as_deref(), Some("b"));
        crate::busyseen::note_now("b", 300);
        assert_eq!(picked(&fleet, 2, Some(&placer)), None);
        Ok(())
    }
}
