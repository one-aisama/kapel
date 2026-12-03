//! The harness of a fleet: each executor is asked for on the device the placer picks (R-005, R-063, R-064, R-115).

use crate::harness::LocalHarness;
use crate::placer::Placer;
use crate::remoteclone::RemoteRepo;
use kapel_gate::reviewtask::ParentText;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_sessions::{Started, WorkerRequest};
use kapel_wire::sessionexec::Harness;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Asks for the sessions of a run over this device and the ssh devices of the fleet.
pub struct FleetHarness {
    pub local: LocalHarness,
    pub fleet: BTreeMap<String, Arc<RemoteRepo>>,
    pub placer: Placer,
    /// Session number -> the ssh device its executor was placed on.
    placed: HashMap<String, String>,
}

impl FleetHarness {
    pub fn new(local: LocalHarness, fleet: BTreeMap<String, Arc<RemoteRepo>>, placer: Placer) -> FleetHarness {
        FleetHarness {
            local,
            fleet,
            placer,
            placed: HashMap::new(),
        }
    }

    /// Moves an executor's request to the picked device; the local one stays as it is.
    fn place(&mut self, request: &mut WorkerRequest, unit: &str) -> Result<(), String> {
        let device = self.placer.pick(&self.local.parts().project.name, unit)?;
        if device == "local" {
            return Ok(());
        }
        let unknown = || format!("the picked device {device} is not in the fleet");
        let remote = self.fleet.get(&device).ok_or_else(unknown)?;
        request.session.folder = remote.folder(unit);
        request.session.device.clone_from(&device);
        self.placed.insert(request.number.clone(), device);
        Ok(())
    }
}

impl Harness for FleetHarness {
    fn unit_system(&mut self, system: Option<String>) {
        self.local.unit_system(system);
    }

    fn replan(&mut self, plan: &PlanFile) {
        self.local.replan(plan);
    }

    fn request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String> {
        let mut request = self.local.request(role, unit)?;
        if role == Role::Executor
            && let Err(error) = self.place(&mut request, unit)
        {
            // The number is never launched.
            drop(self.local.take_asked(&request.number));
            return Err(error);
        }
        Ok(request)
    }

    fn parents(&mut self, unit: &str) -> Vec<ParentText> {
        self.local.parents(unit)
    }

    fn base(&mut self, unit: &str) -> Option<String> {
        self.local.base(unit)
    }

    fn launch(&mut self, started: &Started) -> Result<(), String> {
        let number = &started.record.number;
        let Some(device) = self.placed.remove(number) else {
            return self.local.launch(started);
        };
        // A number is launched once, also when the launch fails.
        drop(self.local.take_asked(number));
        Err(format!("the remote launch on device {device} is not built yet"))
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::harness::tests::{Dir, harness};
    use crate::placer::Offer;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use kapel_runs::device::DeviceView;
    use kapel_runs::run::Os;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// A fleet of the ssh device `dev-a`; the placer is offered the device `offered` only.
    fn setup(name: &str, offered: Option<&str>) -> Result<(Fixture, FleetHarness), Box<dyn std::error::Error>> {
        let fixture = Fixture::new(name, LOCAL_SH);
        // The fixture removes the folder; the borrowed Dir must not.
        let dir = std::mem::ManuallyDrop::new(Dir(fixture.0.clone()));
        let local = harness(&dir, "claude")?;
        let placer = Placer::default();
        if let Some(id) = offered {
            let text = format!(
                "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\n\
                 env_version = \"1\"\nprojects = [\"demo\"]\nkind = \"own\"\n\
                 [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\n"
            );
            let mut offer = Offer::default();
            let card = kapel_device::parse_devices(&text).map_err(|e| e.to_string())?.remove(0);
            offer.cards.insert(id.into(), card);
            offer.views.push(DeviceView {
                name: id.into(),
                os: Os::Linux,
                programs: Default::default(),
                total_memory_mb: 1024,
                free_memory_mb: 1024,
                free_cpu_percent: 80,
            });
            placer.publish(offer);
        }
        let fleet = BTreeMap::from([("dev-a".to_string(), Arc::new(fixture.remote()))]);
        Ok((fixture, FleetHarness::new(local, fleet, placer)))
    }

    #[test]
    fn a_pick_gives_its_device_and_folder() -> Outcome {
        for (name, device) in [("fleet-ssh", "dev-a"), ("fleet-local", "local")] {
            let (fixture, mut harness) = setup(name, Some(device))?;
            let folder = match device {
                "local" => fixture.0.join("units").join("U-1").to_string_lossy().into_owned(),
                _ => fixture.remote().folder("U-1"),
            };
            let session = harness.request(Role::Executor, "U-1")?.session;
            assert_eq!((session.device.as_str(), session.folder), (device, folder));
        }
        Ok(())
    }

    #[test]
    fn no_pick_and_a_pick_outside_the_fleet_are_errors() -> Outcome {
        for (name, offered, error) in [
            ("fleet-none", None, "no device can take the line of unit U-1 of demo"),
            (
                "fleet-ghost",
                Some("ghost"),
                "the picked device ghost is not in the fleet",
            ),
        ] {
            let (_fixture, mut harness) = setup(name, offered)?;
            assert_eq!(harness.request(Role::Executor, "U-1").err(), Some(error.to_string()));
            // The harness of the tests starts its numbers at 7.
            assert!(harness.local.take_asked("7").is_err());
        }
        Ok(())
    }
}
