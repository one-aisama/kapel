//! The harness of a remote device: workers are sessions that run over ssh (R-005, R-013, R-057).

use crate::claudeargs::claude_flags;
use crate::fleetharness::launch_review;
use crate::harness::LocalHarness;
use crate::host::{Launching, Tag};
use crate::placer::lacks;
use crate::remoteclone::{RemoteRepo, create};
use crate::remotelaunch::{launcher_text, linux_launch, windows_launch};
use crate::unitdirs;
use kapel_device::Os;
use kapel_gate::reviewtask::ParentText;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_runs::run::Requirements;
use kapel_sessions::{
    Notes, PlanTools, SessionBrief, SessionExtras, SessionGift, Started, WorkerRequest, brief_of, executor_rules,
    gift_args, guard_main,
};
use kapel_wire::sessionexec::Harness;
use serde_json::json;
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

    fn role_model(&mut self, model: Option<String>) {
        self.local.role_model(model);
    }

    fn gift(&mut self, gift: SessionGift) {
        self.local.gift(gift);
    }

    fn replan(&mut self, plan: &PlanFile) {
        self.local.replan(plan);
    }

    fn must_wait(&mut self, _unit: &str, needs: &Requirements) -> bool {
        // The handle knows the system only: the programs and the memory of the device are unknown.
        let programs = needs.programs.iter().cloned().collect();
        let name = self.remote.device.id.as_str();
        lacks(needs, name, self.remote.os, programs, u64::MAX)
    }

    fn request(&mut self, role: Role, unit: &str) -> Result<WorkerRequest, String> {
        let mut request = self.local.request(role, unit)?;
        // A reviewer runs on the core, in its own clone (R-057).
        if role == Role::Reviewer {
            let folder = self
                .local
                .parts()
                .units
                .join(format!("review-{unit}-{}", request.number));
            request.session.folder = folder.to_string_lossy().into_owned();
        } else if role == Role::Executor {
            request.session.device = self.remote.device.id.as_str().into();
            request.session.folder = self.remote.folder(unit);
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
        // A sub-center runs on this device (R-016).
        if started.record.role == Role::Center {
            return self.local.launch(started);
        }
        let launched = launch_remote(&mut self.local, &self.remote, started);
        // A gift serves one launch: a refused one forgets it too.
        self.local.take_gift();
        launched
    }
}

/// An executor's folder is made on the device, or reused for a rework; a reviewer starts in a clone on the core.
pub(crate) fn launch_remote(local: &mut LocalHarness, remote: &RemoteRepo, started: &Started) -> Result<(), String> {
    let record = &started.record;
    let unit = local.take_asked(&record.number)?;
    let parts = local.parts();
    let based = unitdirs::base_of(&parts.units, &unit);
    let rules = match (record.role, based) {
        (Role::Executor, None) => {
            let tip = unitdirs::main_tip(&parts.repo, &parts.project.main_branch).ok_or("no tip of the main branch")?;
            create(remote, &parts.repo, &unit, &tip)?;
            let file = parts.units.join(format!("{unit}.base"));
            std::fs::create_dir_all(&parts.units).map_err(|e| e.to_string())?;
            std::fs::write(&file, tip).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
            executor_rules()
        }
        (Role::Executor, Some(base)) => {
            // A line retried on another device has the base but no folder there.
            let probe = ["-C", &remote.folder(&unit), "rev-parse", "--git-dir"];
            if remote.git(&probe, &[], b"")?.code != 0 {
                create(remote, &parts.repo, &unit, &base)?;
            }
            executor_rules()
        }
        (Role::Reviewer, Some(_)) => return launch_review(local, started, unit),
        (Role::Reviewer, None) => return Err(format!("there is no base of unit {unit}")),
        _ => return Err("a remote run starts executors and reviewers only".into()),
    };
    let gift = local.take_gift();
    let parts = local.parts();
    let windows = remote.os == Os::Windows;
    let plan = brief_of(&parts.plan, Some(&unit));
    let notes = Notes::default();
    // The files are on the device: no code tools and no read guard.
    let mut extras = SessionExtras {
        notes: notes.clone(),
        ..SessionExtras::default()
    };
    if !windows {
        extras.tools.push(Box::new(PlanTools(SessionBrief {
            unit: Some(unit.clone()),
            plan: plan.clone(),
            task: started.prompt.clone(),
            notes: notes.clone(),
        })));
    }
    let launch = started
        .launch_with(remote.os, rules, extras)
        .map_err(|e| e.to_string())?;
    let args = if windows {
        let reason = "the cmd launcher of Windows takes no quoted JSON";
        let data = json!({ "session": record.number, "reason": reason });
        notes.add("session_gift_skipped", data);
        launch.args
    } else {
        gift_args(&gift, &plan, launch.args).map_err(|e| e.to_string())?
    };
    let (flags, folder, target) = (claude_flags(record, args), remote.folder(&unit), &remote.device.target);
    let (program, args) = if windows {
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
    let rule = guard_main(parts.project.main_branch.clone(), launch.rule);
    let (hooks, prompt, pin) = (launch.hooks, started.prompt.clone(), parts.pin.clone());
    parts.host.launch(Launching {
        tag,
        program,
        args,
        hooks,
        rule,
        prompt,
        pin,
        notes,
    })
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
    fn a_run_waits_only_for_another_device_or_system_than_the_pinned_one() -> Outcome {
        let (_fixture, mut harness) = setup("wait")?;
        for (needs, waits) in [
            ("{}", false),
            (r#"{"os":"linux","device":"dev-a"}"#, false),
            (r#"{"programs":["unheard-of"],"min_memory_mb":9000000}"#, false),
            (r#"{"os":"windows"}"#, true),
            (r#"{"device":"local"}"#, true),
        ] {
            let parsed = Requirements::from_json(needs).map_err(|e| format!("{e:?}"))?;
            assert_eq!(harness.must_wait("U-1", &parsed), waits, "{needs}");
        }
        Ok(())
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
    fn a_sub_center_is_asked_for_and_started_on_this_device() -> Outcome {
        let (fixture, mut harness) = setup("center")?;
        let request = harness.request(Role::Center, "")?;
        let folder = fixture.0.join("units").join(format!("sub-{}", request.number));
        assert_eq!(request.session.device, "local");
        assert_eq!(std::path::Path::new(&request.session.folder), folder);
        let started =
            kapel_sessions::start_center(request, "demo", "", "lead".into()).map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        assert!(folder.is_dir());
        Ok(())
    }

    /// The next executor session of U-1, as the sessions layer starts it.
    fn executor(harness: &mut RemoteHarness) -> Result<Started, Box<dyn std::error::Error>> {
        let request = harness.request(Role::Executor, "U-1")?;
        let statuses = HashMap::from([("U-1".to_string(), kapel_model::UnitStatus::Running)]);
        let rules = kapel_env::coderules::CodeRules::new(Vec::new()).map_err(|e| format!("{e:?}"))?;
        let plan = &harness.local.parts().plan;
        let started = kapel_sessions::start_executor(request, "demo", "U-1", plan, &statuses, &rules, None)
            .map_err(|refused| refused.error)?;
        Ok(started)
    }

    #[test]
    fn an_executor_launch_makes_the_folder_writes_the_base_and_starts_claude_in_it() -> Outcome {
        let (fixture, mut harness) = setup("launch")?;
        harness.gift(SessionGift {
            prompt: "rule: it's \"tested\" first".into(),
            ..SessionGift::default()
        });
        let started = executor(&mut harness)?;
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
        for flag in [
            "--setting-sources=",
            "--settings",
            "--append-system-prompt",
            "--mcp-config",
        ] {
            assert!(seen.lines().any(|line| line == flag), "{flag}: {seen}");
        }
        for text in ["rule: it's \"tested\" first", "item P-001: Item"] {
            assert!(seen.contains(text), "{text}: {seen}");
        }
        assert_eq!(harness.base("U-1").map(|base| base.len()), Some(40));
        Ok(())
    }

    #[test]
    fn a_based_unit_gets_a_missing_folder_at_its_base_and_an_existing_one_is_reused_untouched() -> Outcome {
        let (fixture, mut harness) = setup("based")?;
        let repo = fixture.0.join("repo");
        let tip = || core_git(&repo, &["rev-parse", "HEAD"]);
        let base = String::from_utf8(tip()?)?.trim().to_string();
        let units = harness.local.parts().units.clone();
        std::fs::create_dir_all(&units)?;
        std::fs::write(units.join("U-1.base"), &base)?;
        // The main branch moves on, so the recorded base is not its tip.
        let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
        let commit = [
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "two",
        ];
        core_git(&repo, &[&identity[..], &commit[..]].concat())?;
        let folder = std::path::PathBuf::from(harness.remote.folder("U-1"));
        assert!(!folder.exists());
        let started = executor(&mut harness)?;
        harness.launch(&started)?;
        let head = core_git(&folder, &["rev-parse", "HEAD"])?;
        assert_eq!(String::from_utf8(head)?.trim(), base);
        core_git(&folder, &[&identity[..], &commit[..]].concat())?;
        std::fs::write(folder.join("work.txt"), "unfinished")?;
        let worked = core_git(&folder, &["rev-parse", "HEAD"])?;
        let started = executor(&mut harness)?;
        harness.launch(&started)?;
        assert_eq!(core_git(&folder, &["rev-parse", "HEAD"])?, worked);
        assert_eq!(std::fs::read_to_string(folder.join("work.txt"))?, "unfinished");
        assert_eq!(harness.base("U-1"), Some(base));
        Ok(())
    }

    #[test]
    fn a_reviewer_is_asked_on_the_core_and_starts_in_a_clone_at_the_unit_branch() -> Outcome {
        let (fixture, mut harness) = setup("review")?;
        let repo = fixture.0.join("repo");
        let base = String::from_utf8(core_git(&repo, &["rev-parse", "HEAD"])?)?
            .trim()
            .to_string();
        let units = harness.local.parts().units.clone();
        std::fs::create_dir_all(&units)?;
        std::fs::write(units.join("U-1.base"), &base)?;
        // The handed-in branch is ahead of the main branch.
        let identity = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgsign=false",
        ];
        core_git(&repo, &["checkout", "-q", "-b", "unit/U-1"])?;
        core_git(
            &repo,
            &[&identity[..], &["commit", "-q", "--allow-empty", "-m", "work"]].concat(),
        )?;
        let tip = String::from_utf8(core_git(&repo, &["rev-parse", "HEAD"])?)?
            .trim()
            .to_string();
        core_git(&repo, &["checkout", "-q", "main"])?;
        let request = harness.request(Role::Reviewer, "U-1")?;
        let clone = units.join(format!("review-U-1-{}", request.number));
        let session = &request.session;
        assert_eq!(session.device, "local");
        assert_eq!(std::path::Path::new(&session.folder), clone);
        let (plan, parents) = (harness.local.parts().plan.clone(), harness.parents("U-1"));
        let started = kapel_sessions::start_reviewer(request, "demo", "U-1", &plan, &parents, &base, &tip)
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        let seen_file = fixture.0.join("claude.seen");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        assert_eq!(seen.lines().next(), Some(clone.to_string_lossy().as_ref()));
        let head = core_git(&clone, &["rev-parse", "HEAD"])?;
        assert_eq!(String::from_utf8(head)?.trim(), tip);
        Ok(())
    }

    #[test]
    fn a_windows_launch_adds_no_gift_and_notes_that() -> Outcome {
        // This stand-in ssh takes the upload and then holds the session open.
        let fixture = Fixture::new("windows", "cat > /dev/null");
        let dir = std::mem::ManuallyDrop::new(Dir(fixture.0.clone()));
        let mut remote = fixture.remote();
        remote.os = Os::Windows;
        // With a recorded base and a folder that answers, nothing is cloned.
        let local = harness(&dir, "claude")?;
        std::fs::create_dir_all(&local.parts().units)?;
        std::fs::write(local.parts().units.join("U-1.base"), "b0")?;
        let remote = Arc::new(remote);
        let mut harness = RemoteHarness { local, remote };
        harness.gift(SessionGift::default());
        let started = executor(&mut harness)?;
        harness.launch(&started)?;
        let host = &harness.local.parts().host;
        host.close(&started.record.number);
        let deadline = Instant::now() + Duration::from_secs(10);
        let note = loop {
            let noted = host.drain().into_iter().find_map(|event| match event.seen {
                crate::host::Seen::Note(note) => Some(note),
                _ => None,
            });
            if let Some(note) = noted {
                break note;
            }
            assert!(Instant::now() < deadline, "no note");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(note.kind, "session_gift_skipped");
        assert_eq!(note.data["session"], started.record.number.as_str());
        assert!(note.data["reason"].is_string());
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
