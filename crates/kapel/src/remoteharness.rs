//! The harness of a remote device: workers are sessions that run over ssh (R-005, R-013, R-057).

use crate::harness::LocalHarness;
use crate::remoteclone::RemoteRepo;
use crate::unitdirs;
use kapel_gate::reviewtask::ParentText;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_sessions::{Started, WorkerRequest};
use kapel_wire::sessionexec::Harness;
use std::sync::Arc;

/// Asks for the sessions of a run on one ssh device; the core's own folders keep the bases.
pub struct RemoteHarness {
    pub local: LocalHarness,
    pub remote: Arc<RemoteRepo>,
}

impl Harness for RemoteHarness {
    fn unit_system(&mut self, system: Option<String>) {
        self.local.unit_system(system);
    }

    fn replan(&mut self, plan: &PlanFile) {
        self.local.replan(plan);
    }

    fn request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String> {
        let mut request = self.local.request(role, unit)?;
        request.session.device = self.remote.device.id.as_str().into();
        request.session.folder = self.remote.folder(unit);
        Ok(request)
    }

    fn parents(&mut self, unit: &str) -> Vec<ParentText> {
        self.local.parents(unit)
    }

    fn base(&mut self, unit: &str) -> Option<String> {
        self.local.base(unit)
    }

    /// A reviewer needs the base of the unit; the executor branch is not built yet.
    fn launch(&mut self, started: &Started) -> Result<(), String> {
        let unit = self.local.take_asked(&started.record.number)?;
        match started.record.role {
            Role::Executor => Err("the launch of a remote executor is not built yet".into()),
            Role::Reviewer => match unitdirs::base_of(&self.local.parts().units, &unit) {
                Some(_) => Err("the launch of a remote reviewer is not built yet".into()),
                None => Err(format!("there is no base of unit {unit}")),
            },
            _ => Err("a remote run starts executors and reviewers only".into()),
        }
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::harness::tests::{Dir, harness};
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// A harness over the stand-in ssh.
    fn setup(name: &str) -> Result<(Fixture, RemoteHarness), Box<dyn std::error::Error>> {
        let fixture = Fixture::new(name, LOCAL_SH);
        // The fixture removes the folder; the borrowed Dir must not.
        let dir = std::mem::ManuallyDrop::new(Dir(fixture.0.clone()));
        let local = harness(&dir, "claude")?;
        let remote = Arc::new(fixture.remote());
        Ok((fixture, RemoteHarness { local, remote }))
    }

    #[test]
    fn a_request_has_the_device_and_the_remote_folder() -> Outcome {
        let (_fixture, mut harness) = setup("request")?;
        let session = harness.request(Role::Executor, "U-1")?.session;
        assert_eq!(session.device, "dev-a");
        assert_eq!(session.folder, harness.remote.folder("U-1"));
        Ok(())
    }

    #[test]
    fn a_reviewer_without_a_base_is_refused() -> Outcome {
        let (_fixture, mut harness) = setup("reviewer")?;
        let request = harness.request(Role::Reviewer, "U-1")?;
        let (plan, parents) = (harness.local.parts().plan.clone(), harness.parents("U-1"));
        let started = kapel_sessions::start_reviewer(request, "demo", "U-1", &plan, &parents, "b0", "c1")
            .map_err(|refused| refused.error)?;
        assert_eq!(harness.launch(&started), Err("there is no base of unit U-1".into()));
        Ok(())
    }
}
