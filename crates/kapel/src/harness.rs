//! The harness of a local run: workers are sessions of the session host on this device (R-005, R-013).

use crate::claudeargs::claude_args;
use crate::host::{Host, Launching, Tag};
use crate::localos::local_os;
use crate::sessiontask::Pin;
use crate::unitdirs;
use kapel_gate::reviewtask::ParentText;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{NewSession, PermRule, Permissions, StartItem, Started, SystemRef, WorkerRequest};
use kapel_sessions::{executor_rules, reviewer_rules};
use kapel_wire::sessionexec::Harness;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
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
    /// What every worker's init line has to show; None checks nothing.
    pub pin: Option<Pin>,
}

/// Asks for the executor and reviewer sessions of a local run.
pub struct LocalHarness {
    parts: HarnessParts,
    next_number: u64,
    /// Session number -> the unit it was requested for.
    asked: HashMap<String, String>,
    /// The system of the next worker request's unit; None means the project name.
    unit_system: Option<String>,
    /// The system's model for the next worker request; None means the project file's model.
    role_model: Option<String>,
}

impl LocalHarness {
    pub fn new(parts: HarnessParts, next_number: u64) -> LocalHarness {
        LocalHarness {
            parts,
            next_number,
            asked: HashMap::new(),
            unit_system: None,
            role_model: None,
        }
    }

    pub(crate) fn parts(&self) -> &HarnessParts {
        &self.parts
    }

    /// The unit a session number was asked for; the number is forgotten.
    pub(crate) fn take_asked(&mut self, number: &str) -> Result<String, String> {
        self.asked
            .remove(number)
            .ok_or_else(|| format!("session {number} was not asked for"))
    }

    /// What the start of a worker on `unit` asks for; remembers which unit the number is for.
    pub(crate) fn worker_request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String> {
        // Taken first: whatever this request ends in, the next one does not see it.
        let system = self.unit_system.take();
        let model = self.role_model.take();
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
                model: model.unwrap_or_else(|| setting.model.clone()),
                effort: setting.effort,
                permissions: Permissions::Default,
                started_by: None,
            },
            system: SystemRef {
                name: system.unwrap_or_else(|| project.name.clone()),
                package_version: project.env_version.clone(),
            },
            number,
            inputs: vec![WorkerInput::Task],
            items: vec![StartItem::Rules],
        })
    }
}

impl Harness for LocalHarness {
    fn unit_system(&mut self, system: Option<String>) {
        self.unit_system = system;
    }

    fn role_model(&mut self, model: Option<String>) {
        self.role_model = model;
    }

    fn replan(&mut self, plan: &PlanFile) {
        self.parts.plan = plan.clone();
    }

    fn request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String> {
        self.worker_request(role, unit)
    }

    fn parents(&mut self, unit: &str) -> Vec<ParentText> {
        unitdirs::parent_texts(&self.parts.plan, &self.parts.requirements, unit)
    }

    fn base(&mut self, unit: &str) -> Option<String> {
        unitdirs::base_of(&self.parts.units, unit)
    }

    /// An executor's unit folder is made or reused here; a reviewer's must be there already.
    /// A number is launched once: it is forgotten here, also when the launch fails.
    fn launch(&mut self, started: &Started) -> Result<(), String> {
        let (parts, record) = (&self.parts, &started.record);
        let unknown = || format!("session {} was not asked for", record.number);
        let unit = self.asked.remove(&record.number).ok_or_else(unknown)?;
        let (folder, rules) = match record.role {
            Role::Executor => {
                let main = &parts.project.main_branch;
                let folder = unitdirs::ensure_unit_folder(&parts.repo, &parts.units, &unit, main)?;
                (folder, executor_rules())
            }
            Role::Reviewer => {
                let folder = parts.units.join(&unit);
                if !folder.is_dir() {
                    return Err(format!("there is no unit folder {}", folder.display()));
                }
                (folder, reviewer_rules())
            }
            _ => return Err(ROLES.into()),
        };
        self.start_in(started, unit, &folder, rules)
    }
}

impl LocalHarness {
    /// Starts the session of `started` for `unit` on this device, in `folder`.
    pub(crate) fn start_in(
        &self,
        started: &Started,
        unit: String,
        folder: &Path,
        rules: Vec<PermRule>,
    ) -> Result<(), String> {
        let (parts, record) = (&self.parts, &started.record);
        let launch = started.launch(local_os(), rules).map_err(|e| e.to_string())?;
        parts.host.launch(Launching {
            tag: Tag {
                record: record.clone(),
                unit,
            },
            program: "sh".into(),
            args: claude_args(record, &parts.claude, folder, launch.args),
            hooks: launch.hooks,
            rule: launch.rule,
            prompt: started.prompt.clone(),
            pin: parts.pin.clone(),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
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
item = [{ id = "P-001", title = "Item", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-001", title = "One", files = [], size = 10, what = "do one" }]
"#;

    const REQUIREMENTS: &str = "### R-001 First\n- What: one\n";

    /// A temp folder that is removed when dropped, also when an assert fails.
    pub(crate) struct Dir(pub(crate) PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn temp(name: &str) -> Dir {
        Dir(std::env::temp_dir().join(format!("kapel-harness-{}-{name}", std::process::id())))
    }

    pub(crate) fn harness(dir: &Dir, claude: &str) -> Result<LocalHarness, Box<dyn std::error::Error>> {
        let parts = HarnessParts {
            repo: dir.0.join("repo"),
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?,
            requirements: REQUIREMENTS.into(),
            claude: claude.into(),
            host: Arc::new(Host::new()?),
            pin: None,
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

    #[test]
    fn a_request_carries_the_unit_system_and_else_the_project_name() -> Outcome {
        let dir = temp("system");
        let mut harness = harness(&dir, "claude")?;
        harness.unit_system(Some("web".into()));
        let got = harness.request(Role::Executor, "U-1")?.system;
        assert_eq!((got.name.as_str(), got.package_version.as_str()), ("web", "3"));
        harness.unit_system(None);
        assert_eq!(harness.request(Role::Executor, "U-2")?.system.name, "demo");
        Ok(())
    }

    #[test]
    fn a_request_carries_the_system_model_once_and_else_the_project_files() -> Outcome {
        let dir = temp("model");
        let mut harness = harness(&dir, "claude")?;
        harness.role_model(Some("model-s".into()));
        assert_eq!(harness.request(Role::Executor, "U-1")?.session.model, "model-s");
        assert_eq!(harness.request(Role::Executor, "U-2")?.session.model, "model-a");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn an_executor_launch_makes_the_unit_folder_and_a_reviewer_runs_in_it() -> Outcome {
        use std::process::Command;
        use std::time::{Duration, Instant};
        let dir = temp("launch");
        let repo = dir.0.join("repo");
        std::fs::create_dir_all(&repo)?;
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["commit", "-q", "--allow-empty", "--no-gpg-sign", "-m", "c"],
        ] {
            let mut git = Command::new("git");
            git.args(["-c", "user.name=t", "-c", "user.email=t@localhost", "-C"]);
            assert!(git.arg(&repo).args(args).status()?.success(), "git {args:?}");
        }
        let claude = dir.0.join("claude");
        let script = r#"#!/bin/sh
{ pwd; printf '%s\n' "$@"; } > "$0.part" && mv "$0.part" "$0.seen"
cat > /dev/null
"#;
        // A child writes the script: no handle of this process can keep it busy when it is run.
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = Command::new("sh");
        sh.args(["-c", write, "sh", script]).arg(&claude);
        assert!(sh.status()?.success());
        let mut harness = harness(&dir, &claude.to_string_lossy())?;
        let request = harness.request(Role::Executor, "U-1")?;
        let statuses = HashMap::from([("U-1".to_string(), kapel_model::UnitStatus::Running)]);
        let rules = kapel_env::coderules::CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = &harness.parts.plan;
        let started = kapel_sessions::start_executor(request, "demo", "U-1", plan, &statuses, &rules, None)
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        let again = format!("session {} was not asked for", started.record.number);
        assert_eq!(harness.launch(&started), Err(again));
        let seen_file = dir.0.join("claude.seen");
        let wait_seen = || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !seen_file.exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::fs::read_to_string(&seen_file)
        };
        let seen = wait_seen()?;
        let lines: Vec<&str> = seen.lines().collect();
        let folder = dir.0.join("units").join("U-1");
        assert_eq!(lines.first().map(PathBuf::from).as_ref(), Some(&folder));
        assert!(lines.windows(2).any(|pair| pair == ["--model", "model-a"]), "{seen}");
        for flag in ["--setting-sources=", "--settings"] {
            assert!(lines.contains(&flag), "{flag}: {seen}");
        }
        let base = harness.base("U-1").ok_or("no base")?;
        std::fs::remove_file(&seen_file)?;
        let request = harness.request(Role::Reviewer, "U-1")?;
        let parents = harness.parents("U-1");
        let plan = &harness.parts.plan;
        let started = kapel_sessions::start_reviewer(request, "demo", "U-1", plan, &parents, &base, &base)
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        let seen = wait_seen()?;
        let lines: Vec<&str> = seen.lines().collect();
        assert_eq!(lines.first().map(PathBuf::from), Some(folder));
        assert!(lines.windows(2).any(|pair| pair == ["--model", "model-b"]), "{seen}");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn an_unasked_number_and_a_reviewer_without_a_unit_folder_are_refused() -> Outcome {
        let dir = temp("refused");
        let mut harness = harness(&dir, "claude")?;
        let parents = harness.parents("U-1");
        let asked = harness.request(Role::Reviewer, "U-1")?;
        let mut unasked = asked.clone();
        unasked.number = "99".into();
        let folder = dir.0.join("units").join("U-1");
        for (request, error) in [
            (unasked, "session 99 was not asked for".to_string()),
            (asked, format!("there is no unit folder {}", folder.display())),
        ] {
            let plan = &harness.parts.plan;
            let started = kapel_sessions::start_reviewer(request, "demo", "U-1", plan, &parents, "b0", "c1")
                .map_err(|refused| refused.error)?;
            assert_eq!(harness.launch(&started), Err(error));
            let again = format!("session {} was not asked for", started.record.number);
            assert_eq!(harness.launch(&started), Err(again));
        }
        assert!(!folder.exists());
        Ok(())
    }
}
