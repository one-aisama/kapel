//! The harness of a remote device: workers are sessions that run over ssh (R-005, R-013, R-057).

use crate::claudeargs::claude_flags;
use crate::harness::LocalHarness;
use crate::host::{Launching, Tag};
use crate::remoteclone::{RemoteRepo, create};
use crate::remotelaunch::{launcher_text, linux_launch, windows_launch};
use crate::unitdirs;
use kapel_device::Os;
use kapel_gate::reviewtask::ParentText;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_sessions::{Started, WorkerRequest, executor_rules};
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

    /// An executor's folder is made on the device, or reused for a rework; the reviewer launch is not built yet.
    fn launch(&mut self, started: &Started) -> Result<(), String> {
        let (remote, record) = (&self.remote, &started.record);
        let unit = self.local.take_asked(&record.number)?;
        let parts = self.local.parts();
        let based = unitdirs::base_of(&parts.units, &unit);
        let rules = match (record.role, based) {
            (Role::Executor, None) => {
                let tip =
                    unitdirs::main_tip(&parts.repo, &parts.project.main_branch).ok_or("no tip of the main branch")?;
                create(remote, &parts.repo, &unit, &tip)?;
                let file = parts.units.join(format!("{unit}.base"));
                std::fs::create_dir_all(&parts.units).map_err(|e| e.to_string())?;
                std::fs::write(&file, tip).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
                executor_rules()
            }
            (Role::Executor, Some(_)) => executor_rules(),
            (Role::Reviewer, Some(_)) => return Err("the launch of a remote reviewer is not built yet".into()),
            (Role::Reviewer, None) => return Err(format!("there is no base of unit {unit}")),
            _ => return Err("a remote run starts executors and reviewers only".into()),
        };
        let launch = started.launch(remote.os, rules).map_err(|e| e.to_string())?;
        let (flags, folder, target) = (
            claude_flags(record, launch.args),
            remote.folder(&unit),
            &remote.device.target,
        );
        let (program, args) = if remote.os == Os::Windows {
            let text = launcher_text(&folder, "claude", &flags)?;
            let path = format!("{}/{}/{unit}.{}.cmd", remote.device.root, remote.project, record.number);
            windows_launch(target, &path, &text)?
        } else {
            linux_launch(target, &folder, &parts.claude, &flags)
        };
        let tag = Tag {
            record: record.clone(),
            unit,
        };
        let (hooks, rule, prompt, pin) = (launch.hooks, launch.rule, started.prompt.clone(), parts.pin.clone());
        parts.host.launch(Launching {
            tag,
            program,
            args,
            hooks,
            rule,
            prompt,
            pin,
        })
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::harness::tests::{Dir, harness};
    use crate::remoteclone::core_git;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use std::collections::HashMap;
    use std::process::Command;
    use std::time::{Duration, Instant};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// A harness over the stand-in ssh; the stand-in claude writes where it ran and its words.
    fn setup(name: &str) -> Result<(Fixture, RemoteHarness), Box<dyn std::error::Error>> {
        let fixture = Fixture::new(name, LOCAL_SH);
        fixture.commit();
        core_git(&fixture.0.join("repo"), &["branch", "-M", "main"])?;
        let claude = fixture.0.join("claude");
        let script =
            "#!/bin/sh\n{ pwd; printf '%s\\n' \"$@\"; } > \"$0.part\" && mv \"$0.part\" \"$0.seen\"\ncat > /dev/null\n";
        // A child writes the script, so it is never busy when run.
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        assert!(
            Command::new("sh")
                .args(["-c", write, "sh", script])
                .arg(&claude)
                .status()?
                .success()
        );
        // The fixture removes the folder; the borrowed Dir must not.
        let dir = std::mem::ManuallyDrop::new(Dir(fixture.0.clone()));
        let local = harness(&dir, &claude.to_string_lossy())?;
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
    fn an_executor_launch_makes_the_folder_writes_the_base_and_starts_claude_in_it() -> Outcome {
        let (fixture, mut harness) = setup("launch")?;
        let request = harness.request(Role::Executor, "U-1")?;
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
        let seen = std::fs::read_to_string(&seen_file)?;
        let folder = harness.remote.folder("U-1");
        assert_eq!(seen.lines().next(), Some(folder.as_str()));
        assert!(std::path::Path::new(&folder).join(".git").exists());
        for flag in ["--setting-sources=", "--settings"] {
            assert!(seen.lines().any(|line| line == flag), "{flag}: {seen}");
        }
        assert_eq!(harness.base("U-1").map(|base| base.len()), Some(40));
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
