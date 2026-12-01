//! The harness of a local run: workers are sessions of the session host on this device (R-005, R-013).

use crate::host::Host;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{NewSession, Permissions, StartItem, SystemRef, WorkerRequest};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

const ROLES: &str = "the local run starts executors and reviewers only";

/// What a local harness works with; `repo` and `units` are absolute.
pub struct HarnessParts {
    pub repo: PathBuf,
    pub units: PathBuf,
    pub project: LocalProject,
    pub plan: PlanFile,
    pub requirements: String,
    pub claude: String,
    pub host: Arc<Host>,
}

/// Asks for the executor and reviewer sessions of a local run.
pub struct LocalHarness {
    parts: HarnessParts,
    next_number: u64,
    /// Session number -> the unit it was requested for.
    asked: HashMap<String, String>,
}

impl LocalHarness {
    pub fn new(parts: HarnessParts, next_number: u64) -> LocalHarness {
        LocalHarness {
            parts,
            next_number,
            asked: HashMap::new(),
        }
    }

    /// What the start of a worker on `unit` asks for; remembers which unit the number is for.
    #[allow(dead_code, reason = "the harness trait that calls it is not there yet")]
    pub(crate) fn worker_request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String> {
        let project = &self.parts.project;
        let setting = match role {
            Role::Executor => &project.roles.executor,
            Role::Reviewer => &project.roles.reviewer,
            _ => return Err(ROLES.into()),
        };
        let number = self.next_number.to_string();
        self.next_number += 1;
        self.asked.insert(number.clone(), unit.into());
        Ok(WorkerRequest {
            session: NewSession {
                device: "local".into(),
                folder: self.parts.units.join(unit).to_string_lossy().into_owned(),
                role,
                model: setting.model.clone(),
                effort: setting.effort,
                permissions: Permissions::Default,
                started_by: None,
            },
            system: SystemRef {
                name: project.name.clone(),
                package_version: project.env_version.clone(),
            },
            number,
            inputs: vec![WorkerInput::Task],
            items: vec![StartItem::Rules],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_sessions::Effort;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const PROJECT: &str = r#"
name = "demo"
plan = "plan.toml"
requirements = "requirements.md"
main_branch = "main"
units_folder = "units"
required_systems = ["linux"]
env_version = "3"
roles.executor = { model = "model-a", effort = "medium" }
roles.reviewer = { model = "model-b", effort = "high" }
"#;

    const PLAN: &str = r#"
wave = 1
unit = [{ id = "U-1", item = "P-001", title = "One", files = [], size = 10, what = "do one" }]
"#;

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn temp(name: &str) -> Dir {
        Dir(std::env::temp_dir().join(format!("kapel-harness-{}-{name}", std::process::id())))
    }

    fn harness(dir: &Dir, claude: &str) -> Result<LocalHarness, Box<dyn std::error::Error>> {
        let parts = HarnessParts {
            repo: dir.0.join("repo"),
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.into(),
            host: Arc::new(Host::new()?),
        };
        Ok(LocalHarness::new(parts, 7))
    }

    #[test]
    fn a_request_follows_the_role_and_numbers_count_up() -> Outcome {
        let dir = temp("request");
        let mut harness = harness(&dir, "claude")?;
        assert!(harness.worker_request(Role::Center, "U-1").is_err());
        for (role, number, model, effort) in [
            (Role::Executor, "7", "model-a", Effort::Medium),
            (Role::Reviewer, "8", "model-b", Effort::High),
        ] {
            let got = harness.worker_request(role, "U-1")?;
            let session = got.session;
            assert_eq!(got.number, number);
            assert_eq!(
                (session.role, session.model.as_str(), session.effort),
                (role, model, effort)
            );
            assert_eq!(session.device, "local");
            assert_eq!(PathBuf::from(session.folder), dir.0.join("units").join("U-1"));
            assert_eq!((session.permissions, session.started_by), (Permissions::Default, None));
            assert_eq!(
                (got.system.name.as_str(), got.system.package_version.as_str()),
                ("demo", "3")
            );
            assert_eq!(got.inputs, [WorkerInput::Task]);
            assert_eq!(got.items, [StartItem::Rules]);
        }
        Ok(())
    }
}
