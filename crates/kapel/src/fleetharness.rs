//! The harness of a fleet: each executor is asked for on the device the placer picks (R-005, R-063, R-064, R-115).

use crate::harness::LocalHarness;
use crate::placer::Placer;
use crate::remoteclone::RemoteRepo;
use crate::remoteenv;
use crate::remoteharness::launch_remote;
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
    placed: HashMap<String, Arc<RemoteRepo>>,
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
        let remote = self.fleet.get(&device).ok_or_else(unknown)?.clone();
        request.session.folder = remote.folder(unit);
        request.session.device = device;
        self.placed.insert(request.number.clone(), remote);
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
        let Some(remote) = self.placed.remove(number) else {
            return self.local.launch(started);
        };
        if let Err(error) = remoteenv::ensure(&remote, &self.local.parts().project) {
            // A number is launched once, also when the launch fails.
            drop(self.local.take_asked(number));
            return Err(error);
        }
        launch_remote(&mut self.local, &remote, started)
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::harness::tests::{Dir, harness};
    use crate::placer::Offer;
    use crate::remoteclone::core_git;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use kapel_runs::device::DeviceView;
    use kapel_runs::run::Os;
    use std::process::Command;
    use std::time::{Duration, Instant};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// A fleet of the stand-in ssh device `dev-a`; the placer is offered the device `offered` only.
    fn setup(name: &str, offered: Option<&str>) -> Result<(Fixture, FleetHarness), Box<dyn std::error::Error>> {
        let fixture = Fixture::new(name, LOCAL_SH);
        fixture.commit();
        core_git(&fixture.0.join("repo"), &["branch", "-M", "main"])?;
        let claude = fixture.0.join("claude");
        let script = "#!/bin/sh\npwd > \"$0.part\" && mv \"$0.part\" \"$0.seen\"\ncat > /dev/null\n";
        // A child writes the script, so it is never busy when run.
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = Command::new("sh");
        assert!(sh.args(["-c", write, "sh", script]).arg(&claude).status()?.success());
        // The fixture removes the folder; the borrowed Dir must not.
        let dir = std::mem::ManuallyDrop::new(Dir(fixture.0.clone()));
        let local = harness(&dir, &claude.to_string_lossy())?;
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

    /// Starts an executor of U-1, checks where it was asked for and where the stand-in claude ran.
    fn runs_on(fixture: &Fixture, harness: &mut FleetHarness, device: &str, folder: &str) -> Outcome {
        let request = harness.request(Role::Executor, "U-1")?;
        let session = &request.session;
        assert_eq!((session.device.as_str(), session.folder.as_str()), (device, folder));
        let statuses = HashMap::from([("U-1".to_string(), kapel_model::UnitStatus::Running)]);
        let rules = kapel_env::coderules::CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = &harness.local.parts().plan;
        let started = kapel_sessions::start_executor(request, "demo", "U-1", plan, &statuses, &rules, None)
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        let seen_file = fixture.0.join("claude.seen");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(&seen_file)?.trim(), folder);
        Ok(())
    }

    #[test]
    fn a_pick_of_the_ssh_device_installs_the_package_and_launches_there() -> Outcome {
        let (fixture, mut harness) = setup("fleet-ssh", Some("dev-a"))?;
        let remote = fixture.remote();
        runs_on(&fixture, &mut harness, "dev-a", &remote.folder("U-1"))?;
        assert!(remoteenv::installed(&remote)?.is_some());
        Ok(())
    }

    #[test]
    fn a_pick_of_local_launches_locally() -> Outcome {
        let (fixture, mut harness) = setup("fleet-local", Some("local"))?;
        let folder = fixture.0.join("units").join("U-1");
        runs_on(&fixture, &mut harness, "local", &folder.to_string_lossy())?;
        assert_eq!(remoteenv::installed(&fixture.remote())?, None);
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
