//! The environment package of every fleet device, checked off the core's turn (R-083, R-037).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kapel_core::core::Core;
use kapel_env::package::Version;
use kapel_journal::Event;
use kapel_project::localproject::LocalProject;

use crate::drive::EnvGate;
use crate::offturn::Pending;
use crate::remoteclone::RemoteRepo;
use crate::{envcheck, remoteenv};

struct Device {
    remote: Arc<RemoteRepo>,
    last_start: Option<u64>,
    /// The last answer; `None` until the first one.
    gate: Option<EnvGate>,
}

/// The package checks of the ssh devices of one project's fleet.
pub struct FleetPackages {
    devices: BTreeMap<String, Device>,
    file: LocalProject,
    expected: Version,
    pending: Pending<Option<Event>>,
}

impl FleetPackages {
    pub fn new(fleet: &BTreeMap<String, Arc<RemoteRepo>>, file: LocalProject) -> Result<Self, String> {
        let expected = envcheck::package(&file)?.version;
        let device = |remote: &Arc<RemoteRepo>| Device {
            remote: remote.clone(),
            last_start: None,
            gate: None,
        };
        Ok(Self {
            devices: fleet.iter().map(|(id, remote)| (id.clone(), device(remote))).collect(),
            file,
            expected,
            pending: Pending::new(),
        })
    }

    /// Journals the answers of the ended checks for `project`, then starts the check of every device whose
    /// last one started `every` or more before `now`.
    pub fn tick(&mut self, core: &mut Core, project: &str, now: u64, every: u64) {
        for (id, answer) in self.pending.finished() {
            // A check that panicked answers nothing.
            let (Some(device), Some(answer)) = (self.devices.get_mut(&id), answer) else {
                continue;
            };
            // The gate's own check is never asked: the answers come from the jobs.
            let gate = device.gate.get_or_insert_with(|| EnvGate::new(&id, Box::new(|| None)));
            gate.settle(core, project, answer);
        }
        for (id, device) in &mut self.devices {
            let due = device.last_start.is_none_or(|last| now.saturating_sub(last) >= every);
            if !due || self.pending.is_running(id) {
                continue;
            }
            let (remote, file, expected) = (device.remote.clone(), self.file.clone(), self.expected);
            let job = move || {
                // A failed install shows in the answer, which tries again and reports it.
                drop(remoteenv::ensure(&remote, &file));
                remoteenv::answer(&remote, &file, expected)
            };
            if self.pending.start(id, Box::new(job)) {
                device.last_start = Some(now);
            }
        }
    }

    /// The devices whose last answer was withheld or which have not answered yet.
    pub fn blocked(&self) -> BTreeSet<String> {
        let blocked = |device: &Device| device.gate.as_ref().is_none_or(|gate| gate.withheld);
        let devices = self.devices.iter().filter(|(_, device)| blocked(device));
        devices.map(|(id, _)| id.clone()).collect()
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use crate::remoteenv::tests::project;
    use kapel_wire::inbox::waiting_from_events;

    /// A fleet of the stand-in device, which holds the package `installed`; the project expects 2.
    fn fleet(name: &str, installed: u32) -> (Fixture, Core, FleetPackages) {
        let fixture = Fixture::new(name, LOCAL_SH);
        let remote = Arc::new(fixture.remote());
        assert_eq!(remoteenv::ensure(&remote, &project(installed)), Ok(()));
        let core = Core::open(&fixture.0.join("journal.jsonl")).unwrap();
        let devices = BTreeMap::from([("dev-a".to_string(), remote)]);
        let packages = FleetPackages::new(&devices, project(2)).unwrap();
        (fixture, core, packages)
    }

    /// Starts a check, waits for its end and takes its answer.
    fn round(packages: &mut FleetPackages, core: &mut Core) {
        packages.tick(core, "demo", 0, 0);
        while packages.pending.is_running("dev-a") {
            std::thread::yield_now();
        }
        packages.tick(core, "demo", 0, u64::MAX);
    }

    fn withheld(core: &Core) -> usize {
        let events = core.events_after(0).iter();
        events.filter(|r| r.event().kind == "unit_withheld").count()
    }

    #[test]
    fn a_device_with_a_newer_package_is_blocked_and_journaled_once() {
        let (_fixture, mut core, mut packages) = fleet("fleet-newer", 3);
        assert_eq!(packages.blocked(), BTreeSet::from(["dev-a".to_string()]));
        round(&mut packages, &mut core);
        round(&mut packages, &mut core);
        assert_eq!(packages.blocked(), BTreeSet::from(["dev-a".to_string()]));
        assert_eq!(withheld(&core), 1);
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
    }

    #[test]
    fn a_device_with_an_older_package_is_installed_and_passes() {
        let (_fixture, mut core, mut packages) = fleet("fleet-older", 1);
        round(&mut packages, &mut core);
        assert!(packages.blocked().is_empty());
        assert_eq!(withheld(&core), 0);
        let found = remoteenv::installed(&packages.devices["dev-a"].remote);
        assert_eq!(found.map(|p| p.map(|p| p.version)), Ok(Some(Version(2))));
    }
}
