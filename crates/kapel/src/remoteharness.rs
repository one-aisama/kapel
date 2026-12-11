//! The harness of a remote device: workers are sessions that run over ssh (R-005, R-013, R-057).

use crate::claudeargs::claude_flags;
use crate::fleetharness::launch_review;
use crate::harness::LocalHarness;
use crate::host::{Launching, Tag};
use crate::keyplace::{key_dir, place_keys};
use crate::placer::lacks;
use crate::projectkeys::read_values;
use crate::remoteclone::RemoteRepo;
use crate::remotedeps;
use crate::remoteenv;
use crate::remotefiles::RemoteFiles;
use crate::remotelaunch::{KeyEnv, linux_launch_keyed, login_launcher_text_keyed, windows_launch, windows_upload_all};
use crate::remoteprep::prepare_folder;
use crate::unitdirs;
use crate::winfiles;
use kapel_device::Os;
use kapel_gate::reviewtask::ParentText;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_runs::run::Requirements;
use kapel_sessions::hardguard::ReadGuard;
use kapel_sessions::{
    Notes, PlanTools, SessionBrief, SessionExtras, SessionGift, SourceTools, Started, WorkerRequest, brief_of,
    executor_rules, gift_args, guard_main,
};
use kapel_wire::sessionexec::Harness;
use kapel_wire::unitdiff::UnitDiffError;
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

    fn reparent(&mut self, pairs: &[(String, String)]) {
        self.local.reparent(pairs);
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

    /// A batch reviewer starts in the project repository, with no clone (R-057).
    fn batch_request(&mut self, first: &str) -> Result<WorkerRequest, String> {
        self.local.batch_request(first)
    }

    fn parents(&mut self, unit: &str) -> Vec<ParentText> {
        self.local.parents(unit)
    }

    fn base(&mut self, unit: &str) -> Option<String> {
        self.local.base(unit)
    }

    fn unit_diff(&self, unit: &str, commit: &str) -> Result<String, UnitDiffError> {
        self.local.unit_diff(unit, commit)
    }

    fn launch(&mut self, started: &Started) -> Result<(), String> {
        // A sub-center and a batch reviewer run on this device, as the local harness starts them (R-016, R-057).
        if started.record.role == Role::Center || self.local.is_batch_review(&started.record) {
            return self.local.launch(started);
        }
        let launched = launch_remote(&mut self.local, &self.remote, started, None);
        // A gift serves one launch: a refused one forgets it too.
        self.local.take_gift();
        launched
    }
}

/// Notes that the session on Windows starts without its gift: a Windows launcher cannot quote the JSON of the gift.
#[allow(
    dead_code,
    reason = "no launch path skips the gift now; the note is kept for one that does"
)]
pub(crate) fn note_gift_skipped(notes: &Notes, session: &str) {
    let reason = "the cmd launcher of Windows takes no quoted JSON";
    let data = json!({ "session": session, "reason": reason });
    notes.add("session_gift_skipped", data);
}

/// An executor's folder is made on the device, or reused for a rework; a reviewer starts in a clone on the core.
/// The turn does the local work only: the ssh work prepares the session off it, and its failure ends the session
/// before its result (R-010, R-064). With `package` the preparation first installs that project's environment
/// package on the device (R-083).
pub(crate) fn launch_remote(
    local: &mut LocalHarness,
    remote: &Arc<RemoteRepo>,
    started: &Started,
    package: Option<LocalProject>,
) -> Result<(), String> {
    let record = &started.record;
    let unit = local.take_asked(&record.number)?;
    let parts = local.parts();
    // The tip an executor's unit starts from; None for a unit that has its base.
    let tip = match (record.role, unitdirs::base_of(&parts.units, &unit)) {
        (Role::Executor, Some(_)) => None,
        (Role::Executor, None) => {
            let tip = unitdirs::main_tip(&parts.repo, &parts.project.main_branch);
            Some(tip.ok_or("no tip of the main branch")?)
        }
        (Role::Reviewer, Some(_)) => return launch_review(local, started, unit),
        (Role::Reviewer, None) => return Err(format!("there is no base of unit {unit}")),
        _ => return Err("a remote run starts executors and reviewers only".into()),
    };
    let gift = local.take_gift();
    let specs = local.project_keys().to_vec();
    let parts = local.parts();
    let windows = remote.os == Os::Windows;
    let plan = brief_of(&parts.plan, Some(&unit));
    let notes = Notes::default();
    // The files are on the device: the narrow reading tools and the read guard go through the remote files.
    let files = RemoteFiles::new(Arc::clone(remote), remote.folder(&unit));
    let read = local.read_limit().map(|lines| ReadGuard {
        limit_lines: usize::try_from(lines).unwrap_or(usize::MAX),
        folder: remote.folder(&unit).into(),
        counter: Some(files.line_counter()),
    });
    let mut extras = SessionExtras {
        notes: notes.clone(),
        read,
        ..SessionExtras::default()
    };
    extras.tools.push(Box::new(SourceTools(Box::new(files))));
    extras.tools.push(Box::new(PlanTools(SessionBrief {
        unit: Some(unit.clone()),
        plan: plan.clone(),
        task: started.prompt.clone(),
        notes: notes.clone(),
    })));
    let launch = started
        .launch_with(remote.os, executor_rules(), extras)
        .map_err(|e| e.to_string())?;
    let args = gift_args(&gift, &plan, launch.args).map_err(|e| e.to_string())?;
    // A Windows launcher takes no quoted JSON: the long arguments go to files beside it.
    let (args, files) = if windows {
        let dir = format!("{}/{}", remote.device.root, remote.project);
        winfiles::file_args(&args, &dir, &format!("{unit}.{}", record.number))?
    } else {
        (args, Vec::new())
    };
    let (flags, folder) = (claude_flags(record, args), remote.folder(&unit));
    // The config folder on the device of the login of the record's connection (R-140).
    let login = parts.host.connection_dir(record.connection.as_deref());
    // The keys of the project the device holds for the session: names and folder only, never a value (R-070).
    let key_env = (!specs.is_empty()).then(|| KeyEnv {
        dir: key_dir(remote),
        names: specs.iter().map(|spec| spec.name.clone()).collect(),
    });
    // The path and the text of the launcher a Windows device gets.
    let launcher = if windows {
        let text = login_launcher_text_keyed(&folder, "claude", &flags, login.as_deref(), key_env.as_ref())?;
        let path = format!("{}/{}/{unit}.{}.cmd", remote.device.root, remote.project, record.number);
        Some((path, text))
    } else {
        None
    };
    let (job_remote, job_unit) = (Arc::clone(remote), unit.clone());
    let (repo, units, claude) = (parts.repo.clone(), parts.units.clone(), parts.claude.clone());
    let job_notes = notes.clone();
    let prepare = Box::new(move || {
        if let Some(project) = package {
            remoteenv::ensure(&job_remote, &project)?;
        }
        prepare_folder(&job_remote, &repo, &units, &job_unit, tip)?;
        if let Some(keys) = &key_env {
            let values = read_values(&specs, |name| std::env::var(name).ok())?;
            place_keys(&job_remote, &values)?;
            let device = job_remote.device.id.as_str();
            job_notes.add("project_keys_placed", json!({ "device": device, "names": keys.names }));
        }
        // A failed install does not stop the session: it starts as today and the reason goes to the error output.
        let words = if launcher.is_some() {
            Vec::new()
        } else {
            remotedeps::session_words(&job_remote, &folder).unwrap_or_else(|reason| {
                eprintln!("kapel: session dependencies: {reason}");
                Vec::new()
            })
        };
        let target = &job_remote.device.target;
        windows_upload_all(target, &files)?;
        match launcher {
            Some((path, text)) => windows_launch(target, &path, &text),
            None => Ok(linux_launch_keyed(
                target,
                &folder,
                &claude,
                &flags,
                login.as_deref(),
                key_env.as_ref(),
                &words,
            )),
        }
    });
    let tag = Tag {
        record: record.clone(),
        unit,
    };
    let rule = guard_main(parts.project.main_branch.clone(), launch.rule);
    let pin = local.pin_on(remote.device.id.as_str());
    let (hooks, prompt) = (launch.hooks, started.prompt.clone());
    let launching = Launching {
        folder: None,
        tag,
        // The preparation gives both.
        program: String::new(),
        args: Vec::new(),
        hooks,
        rule,
        prompt,
        pin,
        notes,
    };
    parts
        .host
        .launch_prepared(launching, remote.device.id.as_str(), prepare)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::harness::tests::{Dir, harness};
    use crate::host::Seen;
    use crate::remoteclone::core_git;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use crate::sessiontask::Pin;
    use kapel_claude::Incoming;
    use kapel_sessions::RejectReason;
    use kapel_sessions::SessionHook;
    use kapel_sessions::startreview::{Additions, BatchReview, start_batch_reviewer};
    use std::collections::HashMap;
    use std::process::Command;
    use std::time::{Duration, Instant};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// A harness over the stand-in ssh; the stand-in claude writes where it ran and its words.
    fn setup(name: &str) -> Result<(Fixture, RemoteHarness), Box<dyn std::error::Error>> {
        setup_over(name, LOCAL_SH)
    }

    /// [`setup`] with this body of the stand-in ssh.
    fn setup_over(name: &str, ssh: &str) -> Result<(Fixture, RemoteHarness), Box<dyn std::error::Error>> {
        let fixture = Fixture::new(name, ssh);
        fixture.commit();
        core_git(&fixture.0.join("repo"), &["branch", "-M", "main"])?;
        let claude = fixture.0.join("claude");
        let script = "#!/bin/sh\n{ pwd; printf '%s\\n' \"$@\"; } > \"$0.part\" && mv \"$0.part\" \"$0.seen\"\n\
            echo '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s\",\"model\":\"m\",\
            \"claude_code_version\":\"2.1.334\",\"capabilities\":[\"a\"]}'\ncat > /dev/null\n";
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
        let dir = std::mem::ManuallyDrop::new(Dir(fixture.0.to_path_buf()));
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

    /// What the stand-in claude wrote, once the prepared session has started it; the next call waits anew.
    fn seen(fixture: &Fixture) -> Result<String, std::io::Error> {
        let seen_file = fixture.0.join("claude.seen");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        std::fs::remove_file(&seen_file)?;
        Ok(seen)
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
    fn an_executor_on_the_device_gets_the_code_tools_and_the_read_limit() -> Outcome {
        let (fixture, harness) = setup("narrow")?;
        let RemoteHarness { local, remote } = harness;
        let mut harness = RemoteHarness {
            local: local.with_read_limit(Some(3)),
            remote,
        };
        let read = |extra: &str| {
            format!(
                r#"{{"type":"control_request","request_id":"{extra}","request":{{"subtype":"hook_callback","callback_id":"read_guard","input":{{"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{{"file_path":"long.rs"{extra_json}}}}}}}}}"#,
                extra_json = if extra == "h2" { r#","limit":2"# } else { "" }
            )
        };
        let list = r#"{"type":"control_request","request_id":"m1","request":{"subtype":"mcp_message","server_name":"kapel","message":{"jsonrpc":"2.0","id":1,"method":"tools/list"}}}"#;
        let call = r#"{"type":"control_request","request_id":"m2","request":{"subtype":"mcp_message","server_name":"kapel","message":{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"code_window","arguments":{"path":"long.rs","start":2,"count":1}}}}}"#;
        let script = format!(
            "#!/bin/sh\nprintf 'a\\nb\\nc\\nd\\n' > long.rs\nwhile read -r line; do case \"$line\" in\n\
             *'\"type\":\"user\"'*) echo '{}'; echo '{}'; echo '{list}'; echo '{call}' ;;\n\
             *'\"type\":\"control_response\"'*) printf '%s\\n' \"$line\" >> \"$0.answers\" ;;\nesac; done\n",
            read("h1"),
            read("h2")
        );
        let claude = fixture.0.join("claude");
        std::fs::write(&claude, script)?;
        let started = executor(&mut harness)?;
        harness.launch(&started)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut answers = String::new();
        while answers.lines().count() < 4 {
            assert!(Instant::now() < deadline, "no answers: {answers}");
            std::thread::sleep(Duration::from_millis(10));
            answers = std::fs::read_to_string(fixture.0.join("claude.answers")).unwrap_or_default();
        }
        let answer = |id: &str| answers.lines().find(|line| line.contains(id)).ok_or("no answer");
        assert!(answer("\"h1\"")?.contains(r#""permissionDecision":"deny""#));
        assert!(!answer("\"h2\"")?.contains("deny"));
        for name in ["code_map", "file_skeleton", "code_window", "code_search"] {
            assert!(answer("\"m1\"")?.contains(name), "{name}");
        }
        assert!(answer("\"m2\"")?.contains("2: b"), "{}", answer("\"m2\"")?);
        let host = &harness.local.parts().host;
        host.close(&started.record.number);
        let note = loop {
            let noted = host.drain().into_iter().find_map(|event| match event.seen {
                Seen::Note(note) if note.kind == "read_refused" => Some(note),
                _ => None,
            });
            if let Some(note) = noted {
                break note;
            }
            assert!(Instant::now() < deadline, "no note");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(note.data["limit"], 3);
        Ok(())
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
        let seen = seen(&fixture)?;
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
    fn an_executor_on_a_linux_device_starts_with_the_prepared_venv_and_a_failed_install_starts_as_today() -> Outcome {
        // The stand-in ssh logs each script; the session install answers a whole venv, or fails.
        let ssh = |install: &str| {
            format!(
                "for last; do :; done\nprintf '%s\\n' \"$last\" >> \"$0.log\"\n\
                 case \"$last\" in *'$V.fp'*) {install} ;; *) exec sh -c \"$last\" ;; esac"
            )
        };
        let launched = |name: &str, install: &str| -> Result<String, Box<dyn std::error::Error>> {
            let (fixture, mut harness) = setup_over(name, &ssh(install))?;
            let started = executor(&mut harness)?;
            harness.launch(&started)?;
            seen(&fixture)?;
            Ok(std::fs::read_to_string(fixture.0.join("ssh.log")).unwrap_or_default())
        };
        let log = launched("deps-ok", "echo /usr/bin; echo v")?;
        for word in [
            "export VIRTUAL_ENV=",
            "proj-a.deps/U-1",
            "/bin:/usr/bin",
            "export PATH=",
        ] {
            assert!(log.contains(word), "{word}: {log}");
        }
        let log = launched("deps-failed", "exit 1")?;
        assert!(!log.contains("export VIRTUAL_ENV"), "{log}");
        assert!(log.contains("exec "), "{log}");
        Ok(())
    }

    fn spec(name: &str, env: &str) -> crate::projectkeys::KeySpec {
        crate::projectkeys::KeySpec {
            project: "demo".into(),
            name: name.into(),
            env: env.into(),
        }
    }

    #[test]
    fn project_keys_are_placed_on_the_device_and_loaded_by_the_launcher_without_a_value_in_the_notes() -> Outcome {
        let (fixture, harness) = setup("keys-placed")?;
        let RemoteHarness { local, remote } = harness;
        let keys = vec![
            spec("TOKEN_A", "CARGO_MANIFEST_DIR"),
            spec("TOKEN_B", "CARGO_PKG_VERSION"),
        ];
        let mut harness = RemoteHarness {
            local: local.with_project_keys(keys),
            remote,
        };
        let script = "#!/bin/sh\n{ echo \"$TOKEN_A\"; echo \"$TOKEN_B\"; } > \"$0.part\" && mv \"$0.part\" \"$0.seen\"\ncat > /dev/null\n";
        std::fs::write(fixture.0.join("claude"), script)?;
        let started = executor(&mut harness)?;
        harness.launch(&started)?;
        let values = [env!("CARGO_MANIFEST_DIR"), env!("CARGO_PKG_VERSION")];
        assert_eq!(seen(&fixture)?, format!("{}\n{}\n", values[0], values[1]));
        let dir = std::path::PathBuf::from(key_dir(&harness.remote));
        assert_eq!(std::fs::read_to_string(dir.join("TOKEN_B"))?, values[1]);
        let host = &harness.local.parts().host;
        host.close(&started.record.number);
        let deadline = Instant::now() + Duration::from_secs(10);
        let note = loop {
            let noted = host.drain().into_iter().find_map(|event| match event.seen {
                Seen::Note(note) if note.kind == "project_keys_placed" => Some(note),
                _ => None,
            });
            if let Some(note) = noted {
                break note;
            }
            assert!(Instant::now() < deadline, "no note");
            std::thread::sleep(Duration::from_millis(10));
        };
        let text = note.data.to_string();
        assert!(text.contains("TOKEN_A") && text.contains("TOKEN_B"), "{text}");
        assert!(values.iter().all(|value| !text.contains(value)), "{text}");
        Ok(())
    }

    #[test]
    fn a_project_without_keys_places_nothing() -> Outcome {
        let (fixture, mut harness) = setup("keys-none")?;
        let started = executor(&mut harness)?;
        harness.launch(&started)?;
        seen(&fixture)?;
        assert!(!std::path::Path::new(&key_dir(&harness.remote)).exists());
        Ok(())
    }

    #[test]
    fn an_unset_variable_fails_the_start_naming_the_key_only() -> Outcome {
        let (fixture, harness) = setup("keys-unset")?;
        let RemoteHarness { local, remote } = harness;
        let keys = vec![spec("TOKEN_A", "KAPEL_TEST_NEVER_SET_VARIABLE")];
        let mut harness = RemoteHarness {
            local: local.with_project_keys(keys),
            remote,
        };
        let started = executor(&mut harness)?;
        harness.launch(&started)?;
        let host = &harness.local.parts().host;
        let deadline = Instant::now() + Duration::from_secs(10);
        let error = loop {
            let closed = host.drain().into_iter().find_map(|event| match event.seen {
                Seen::Closed(Some(error)) => Some(error),
                _ => None,
            });
            if let Some(error) = closed {
                break error;
            }
            assert!(Instant::now() < deadline, "no failure");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(error.contains("TOKEN_A"), "{error}");
        assert!(!fixture.0.join("claude.seen").exists());
        Ok(())
    }

    #[test]
    fn a_launch_returns_while_the_ssh_of_the_device_is_blocked() -> Outcome {
        // Blocked while the file `block` lies beside it; after about ten seconds it gives up as unreachable.
        let blocked =
            r#"n=0; while [ -e "${0%/*}/block" ]; do n=$((n+1)); [ $n -gt 1000 ] && exit 255; sleep 0.01; done"#;
        let (fixture, mut harness) = setup_over("blocked", &format!("{blocked}; {LOCAL_SH}"))?;
        std::fs::write(fixture.0.join("block"), "")?;
        let started = executor(&mut harness)?;
        harness.launch(&started)?;
        assert_eq!(harness.base("U-1"), None);
        std::fs::remove_file(fixture.0.join("block"))?;
        let folder = harness.remote.folder("U-1");
        assert_eq!(seen(&fixture)?.lines().next(), Some(folder.as_str()));
        assert!(harness.base("U-1").is_some());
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
        seen(&fixture)?;
        let head = core_git(&folder, &["rev-parse", "HEAD"])?;
        assert_eq!(String::from_utf8(head)?.trim(), base);
        core_git(&folder, &[&identity[..], &commit[..]].concat())?;
        std::fs::write(folder.join("work.txt"), "unfinished")?;
        let worked = core_git(&folder, &["rev-parse", "HEAD"])?;
        let started = executor(&mut harness)?;
        harness.launch(&started)?;
        seen(&fixture)?;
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
        // The handed-in commit is empty; the trait's default would be an error.
        assert_eq!(harness.unit_diff("U-1", &tip)?, "");
        let request = harness.request(Role::Reviewer, "U-1")?;
        let clone = units.join(format!("review-U-1-{}", request.number));
        let session = &request.session;
        assert_eq!(session.device, "local");
        assert_eq!(std::path::Path::new(&session.folder), clone);
        let (plan, parents) = (harness.local.parts().plan.clone(), harness.parents("U-1"));
        let started = kapel_sessions::start_reviewer(request, "demo", "U-1", &plan, &parents, &base, &tip)
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        let seen = seen(&fixture)?;
        assert_eq!(seen.lines().next(), Some(clone.to_string_lossy().as_ref()));
        let head = core_git(&clone, &["rev-parse", "HEAD"])?;
        assert_eq!(String::from_utf8(head)?.trim(), tip);
        Ok(())
    }

    #[test]
    fn a_batch_reviewer_starts_in_the_project_repository_without_a_clone() -> Outcome {
        let (fixture, mut harness) = setup("batch")?;
        let repo = fixture.0.join("repo");
        let request = harness.batch_request("U-1")?;
        let session = &request.session;
        assert_eq!(
            (session.device.as_str(), std::path::Path::new(&session.folder)),
            ("local", repo.as_path())
        );
        let (plan, parents) = (harness.local.parts().plan.clone(), harness.parents("U-1"));
        let review = BatchReview {
            unit_id: "U-1",
            parents: &parents,
            base: "b0",
            commit: "c1",
        };
        let started = start_batch_reviewer(request, "demo", &plan, &[review], &Additions::default())
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        assert_eq!(seen(&fixture)?.lines().next(), Some(repo.to_string_lossy().as_ref()));
        Ok(())
    }

    /// Why the pin rejected the started session, whose init line says version 2.1.334; the session is closed.
    fn rejection(harness: &RemoteHarness, number: &str) -> Result<Option<RejectReason>, String> {
        let host = &harness.local.parts().host;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut rejected = None;
        while Instant::now() < deadline {
            for event in host
                .drain()
                .into_iter()
                .filter(|event| event.tag.record.number == number)
            {
                match event.seen {
                    Seen::Line(Incoming::Init { .. }) => host.close(number),
                    Seen::Rejected(reason) => rejected = Some(reason),
                    Seen::Closed(_) => return Ok(rejected),
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err(format!("session {number} did not end"))
    }

    #[test]
    fn a_device_session_is_pinned_to_its_card_and_a_core_reviewer_to_the_core() -> Outcome {
        let (fixture, mut harness) = setup("pin")?;
        harness.local.parts.pin = Some(Pin {
            version: Some("2.1.335".into()),
            required: vec!["z".into()],
        });
        let card = json!({"id": "dev-a", "os": "linux", "os_version": "6", "memory_mib": 4096,
            "processor": {"cores": 8, "model": "m"}, "programs": {"claude": "2.1.334"}, "env_version": "3",
            "projects": ["demo"], "kind": "own"});
        harness.local = harness.local.with_device_cards(&[serde_json::from_value(card)?]);
        let started = executor(&mut harness)?;
        harness.launch(&started)?;
        // The card's version passes; the required capabilities stay.
        let missing = vec!["z".to_string()];
        let lacking = RejectReason::MissingCapabilities(missing.clone());
        assert_eq!(rejection(&harness, &started.record.number)?, Some(lacking));
        let base = String::from_utf8(core_git(&fixture.0.join("repo"), &["rev-parse", "HEAD"])?)?;
        core_git(&fixture.0.join("repo"), &["branch", "unit/U-1"])?;
        let request = harness.request(Role::Reviewer, "U-1")?;
        let (plan, parents) = (harness.local.parts().plan.clone(), harness.parents("U-1"));
        let base = base.trim();
        let started = kapel_sessions::start_reviewer(request, "demo", "U-1", &plan, &parents, base, base)
            .map_err(|refused| refused.error)?;
        harness.launch(&started)?;
        let core = RejectReason::VersionMismatch {
            pinned: "2.1.335".into(),
            seen: "2.1.334".into(),
            missing,
        };
        assert_eq!(rejection(&harness, &started.record.number)?, Some(core));
        Ok(())
    }

    #[test]
    fn a_windows_launch_uploads_the_gift_files_and_a_launcher_naming_them() -> Outcome {
        // This stand-in ssh records everything it is sent and holds the session open after its init line.
        let init = r#"{"type":"system","subtype":"init","session_id":"s","model":"m","claude_code_version":"2.0","capabilities":["a"]}"#;
        let record = r#"cat >> "$(dirname "$0")/stdin.log""#;
        let fixture = Fixture::new("windows", &format!("echo '{init}'; {record}"));
        let dir = std::mem::ManuallyDrop::new(Dir(fixture.0.to_path_buf()));
        let mut remote = fixture.remote();
        remote.os = Os::Windows;
        // With a recorded base and a folder that answers, nothing is cloned.
        let local = harness(&dir, "claude")?;
        std::fs::create_dir_all(&local.parts().units)?;
        std::fs::write(local.parts().units.join("U-1.base"), "b0")?;
        let mut harness = RemoteHarness {
            local,
            remote: Arc::new(remote),
        };
        let hook = SessionHook {
            event: "PreToolUse".into(),
            matcher: "Bash".into(),
            command: "gift-hook".into(),
        };
        harness.gift(SessionGift {
            prompt: "rules text".into(),
            hooks: vec![hook],
            ..SessionGift::default()
        });
        let started = executor(&mut harness)?;
        harness.launch(&started)?;
        let log = fixture.0.join("stdin.log");
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut sent = String::new();
        while !sent.contains("--strict-mcp-config") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            sent = std::fs::read_to_string(&log).unwrap_or_default();
        }
        let tag = format!("U-1.{}", started.record.number);
        for part in ["autoMemoryEnabled", "gift-hook", "rules text", "mcpServers", "kapel"] {
            assert!(sent.contains(part), "{part}");
        }
        let root = &harness.remote.device.root;
        for (flag, name) in [
            ("--settings", "settings.json"),
            ("--append-system-prompt-file", "prompt.txt"),
            ("--mcp-config", "mcp-config.json"),
        ] {
            assert!(
                sent.contains(&format!("\"{flag}\" \"{root}/proj-a/{tag}.{name}\"")),
                "{flag}"
            );
        }
        let events = harness.local.parts().host.drain();
        assert!(
            events
                .iter()
                .all(|event| !matches!(&event.seen, crate::host::Seen::Note(n) if n.kind == "session_gift_skipped"))
        );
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
