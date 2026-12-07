//! The session the owner creates: its checks and its launch on this device (R-004).

use crate::centerlaunch::gifted_launch;
use crate::claudeargs::claude_flags;
use crate::host::{Launching, Tag};
use crate::localos::local_os;
use crate::ownersessionssh::Far;
use crate::pagescreation::{CreationParts, launch_recorded};
use crate::remoteharness::note_gift_skipped;
use crate::sessionnumbers::next_name;
use kapel_core::core::Core;
use kapel_device::Os;
use kapel_journal::Recorded;
use kapel_project::folders::ensure_folder;
use kapel_project::projectsystem::current_system;
use kapel_project::registry::registry;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{NewSession, Notes, SessionRecord, StartItem, SystemRef, WorkerRequest};
use kapel_sessions::{guard_main, owner_rules, start_owner};
use kapel_wire::sessionconn::on_connection;
use kapel_wire::systemgift::started_version;
use std::path::{Path, PathBuf};

/// The served project an owner session is created in; its main branch is behind the push guard (R-077).
#[derive(Clone, Copy)]
pub struct OwnerProject<'a> {
    pub name: &'a str,
    pub main_branch: &'a str,
    /// The brief of the project's plan, which the session gets with its system (R-005).
    pub plan: &'a str,
}

/// Launches the session of `project` with the owner's `parameters` on this device and records it;
/// `message` is its first prompt. The model and effort are those of `parameters`, not of `parts`.
pub fn launch_owner(
    parts: &CreationParts,
    core: &mut Core,
    project: OwnerProject,
    parameters: NewSession,
    message: &str,
) -> Result<SessionRecord, String> {
    launch(parts, core, project, parameters, message, None, None)
}

/// Continues the `closed` session of `project` with `message` (R-004): a new session with the same parameters
/// and connection, in which the harness resumes the history of the closed one.
pub fn continue_owner(
    parts: &CreationParts,
    core: &mut Core,
    project: OwnerProject,
    closed: SessionRecord,
    message: &str,
) -> Result<SessionRecord, String> {
    let (parameters, resumed) = continuation(core.events_after(0), closed)?;
    launch(parts, core, project, parameters, message, Some(resumed), None)
}

/// The parameters of the session that continues `closed`, and `closed` with its harness id, for `launch`.
pub(crate) fn continuation(
    events: &[Recorded],
    closed: SessionRecord,
) -> Result<(NewSession, (SessionRecord, String)), String> {
    let harness = harness_session(events, &closed.number)
        .ok_or_else(|| format!("session {} has no harness session to continue", closed.number))?;
    let parameters = NewSession {
        device: closed.device.clone(),
        folder: closed.folder.clone(),
        role: closed.role,
        model: closed.model.clone(),
        effort: closed.effort,
        permissions: closed.permissions,
        started_by: closed.started_by.clone(),
    };
    Ok((parameters, (closed, harness)))
}

/// The harness's own id of session `number`, as its latest session_init in the journal names it.
fn harness_session(events: &[Recorded], number: &str) -> Option<String> {
    let mut latest = events.iter().rev().map(|r| r.event());
    let init = latest.find(|e| e.kind == "session_init" && e.who.session.as_deref() == Some(number))?;
    let id = init.data.as_ref()?.get("harness_session")?.as_str()?;
    Some(id.to_string()).filter(|id| !id.is_empty())
}

/// The launch of both kinds of owner session, with what `prepare` builds from the journal of `core`.
fn launch(
    parts: &CreationParts,
    core: &mut Core,
    project: OwnerProject,
    parameters: NewSession,
    message: &str,
    resumed: Option<(SessionRecord, String)>,
    far: Option<&Far>,
) -> Result<SessionRecord, String> {
    let events = core.events_after(0);
    let launching = prepare(parts, events, project, parameters, message, resumed, far)?;
    launch_recorded(parts, core, project.name, launching)
}

/// Builds, without launching it, the owner session of `project`; `resumed` is the closed session and its harness id.
/// `far` is the ssh device the session runs on, whose folder the caller has checked; without it, this device.
/// A windows device gets its launcher uploaded here.
pub(crate) fn prepare(
    parts: &CreationParts,
    events: &[Recorded],
    project: OwnerProject,
    parameters: NewSession,
    message: &str,
    resumed: Option<(SessionRecord, String)>,
    far: Option<&Far>,
) -> Result<Launching, String> {
    let place = far.map_or("local", |far| far.device.id.as_str());
    if parameters.device != place {
        return Err(format!(
            "a session starts only on {place}, not on {}",
            parameters.device
        ));
    }
    if far.is_none() {
        ensure_folder(Path::new(&parameters.folder), false).map_err(|e| format!("{}: {e}", parameters.folder))?;
    }
    let last = events.last().map_or(0, |r| r.event().seq);
    let seq = last.checked_add(1).ok_or("the journal has no free sequence number")?;
    let OwnerProject {
        name: project,
        main_branch,
        plan,
    } = project;
    let registration = registry(events).into_iter().find(|reg| reg.card.name == project);
    let registration = registration.ok_or("the project is not registered")?;
    let system = current_system(project, events).unwrap_or_else(|| project.to_string());
    let stored = started_version(events, &system)?;
    let request = WorkerRequest {
        session: parameters,
        system: SystemRef {
            name: system,
            package_version: stored.unwrap_or_else(|| registration.package.version.0.to_string()),
        },
        number: next_name(&format!("owner-{seq}"), events),
        inputs: vec![WorkerInput::Task],
        items: vec![StartItem::Rules],
    };
    let mut started =
        start_owner(request, project, message.to_string()).map_err(|refused| refused.error.to_string())?;
    let mut resume_args = Vec::new();
    if let Some((closed, harness)) = resumed {
        started.record = SessionRecord::resume(&closed, started.record.number);
        resume_args = vec!["--resume".to_string(), harness];
    }
    on_connection(&mut started.record, project, events);
    let os = far.map_or_else(local_os, |far| far.os);
    let rules = owner_rules(started.record.role);
    // A windows launcher cannot quote the JSON of the gift, so a session there starts without it.
    let (mut launch, notes) = if os == Os::Windows {
        let notes = Notes::default();
        note_gift_skipped(&notes, &started.record.number);
        (started.launch(os, rules).map_err(|e| e.to_string())?, notes)
    } else {
        let here = far.is_none().then(|| Path::new(&started.record.folder));
        gifted_launch(&started, events, os, rules, plan.to_string(), here)?
    };
    launch.args.extend(resume_args);
    let record = started.record;
    let (program, args, folder) = match far {
        Some(far) => {
            let (program, args) = far.command(&parts.host, &parts.claude, &record, launch.args)?;
            (program, args, None)
        }
        None => {
            let args = claude_flags(&record, launch.args);
            (parts.claude.clone(), args, Some(PathBuf::from(&record.folder)))
        }
    };
    Ok(Launching {
        folder,
        tag: Tag {
            record: record.clone(),
            unit: String::new(),
        },
        program,
        args,
        hooks: launch.hooks,
        rule: guard_main(main_branch.to_string(), launch.rule),
        prompt: started.prompt,
        pin: parts.pin.clone(),
        notes,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::serve::tests::sample;
    use crate::wire_register::register_event;
    use kapel_claude::Incoming;
    use kapel_claude::session::Answer;
    use kapel_journal::{Event, Who};
    use kapel_model::Role;
    use kapel_project::card::ProjectKind;
    use kapel_project::projectsystem::switch_system;
    use kapel_sessions::{Effort, Permissions, created_event};
    use kapel_system::replay::replay;
    use serde_json::json;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const DEMO: OwnerProject = OwnerProject {
        name: "demo",
        main_branch: "main",
        plan: "wave 1",
    };

    #[test]
    fn an_owner_session_gets_its_parameters_or_is_not_recorded() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("ownersession")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        let (registration, event) = registered.ok_or("already registered")?;
        core.record(event)?;
        assert_ne!(registration.package.version.0, 7);
        let claude = dir.0.join("claude");
        let script = r#"#!/bin/sh
{ printf '%s\n' "$@"; while read -r line; do printf '%s\n' "$line"; case "$line" in *'"type":"user"'*) break ;; esac; done
} > "$0.part" && mv "$0.part" "$0.seen"
cat > /dev/null
"#;
        // A child writes the script: no handle of this process can keep it busy when it is run.
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", write, "sh", script]).arg(&claude);
        assert!(sh.status()?.success());
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: claude.to_string_lossy().into_owned(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let asked = NewSession {
            device: "local".into(),
            folder: folder.to_string_lossy().into_owned(),
            role: Role::Executor,
            model: "model-o".into(),
            effort: Effort::High,
            permissions: Permissions::Plan,
            started_by: None,
        };
        let missing = NewSession {
            folder: dir.0.join("none").to_string_lossy().into_owned(),
            ..asked.clone()
        };
        let elsewhere = NewSession {
            device: "far".into(),
            ..asked.clone()
        };
        let before = core.events_after(0).to_vec();
        for (refused, reason) in [(missing, "does not exist"), (elsewhere, "not on far")] {
            let error = launch_owner(&parts, &mut core, DEMO, refused, "look").err();
            assert!(error.as_ref().is_some_and(|e| e.contains(reason)), "{error:?}");
        }
        assert_eq!(core.events_after(0), before);
        let seq = core.next_seq()?;
        let record = launch_owner(&parts, &mut core, DEMO, asked.clone(), "look at the tests")?;
        assert!(record.number.starts_with(&format!("owner-{seq}")), "{}", record.number);
        let seen_file = dir.0.join("claude.seen");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        let lines: Vec<&str> = seen.lines().collect();
        for flag in [
            ["--model", "model-o"],
            ["--effort", "high"],
            ["--permission-mode", "plan"],
        ] {
            assert!(lines.windows(2).any(|pair| pair == flag), "{flag:?}: {seen}");
        }
        assert!(seen.contains("look at the tests"), "{seen}");
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let event = events.find(|e| e.kind == "session_created");
        let data = event.and_then(|e| e.data.as_ref()).ok_or("no session record")?;
        assert_eq!(data, &serde_json::to_value(&record)?);
        let system = json!({"name": "demo", "package_version": registration.package.version.0.to_string()});
        assert_eq!(data["system"], system);

        let closed = SessionRecord {
            connection: Some("second-login".into()),
            ..record
        };
        let before = core.events_after(0).to_vec();
        let error = continue_owner(&parts, &mut core, DEMO, closed.clone(), "go on").err();
        assert!(
            error.as_ref().is_some_and(|e| e.contains("no harness session")),
            "{error:?}"
        );
        assert_eq!(core.events_after(0), before);
        for id in ["h-first", "h-latest"] {
            let mut init = created_event(&closed, "demo");
            init.kind = "session_init".into();
            init.data = json!({"harness_session": id});
            let seq = core.next_seq()?;
            core.record(init.into_event(seq))?;
        }
        // A switch to a stored system of another version: the continued session below keeps its record.
        let content = json!({"name": "other", "logic": "l", "steps": [], "rules": [], "utilities": [],
            "hooks": [], "watchers": [], "counters": [], "plan_template": "t",
            "package": {"version": 7, "elements": [], "docs": []}});
        let stored = json!({"seq": 0, "kind": "system_created", "project": "demo",
            "who": {"role": "center", "session": "s1"}, "data": {"system": "other", "content": content}});
        core.record(serde_json::from_value::<Event>(stored)?)?;
        let store = replay(core.events_after(0).iter().map(|r| r.event())).map_err(|e| format!("{e:?}"))?;
        let owner: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let switched = switch_system("demo", core.events_after(0), owner, "other", &store);
        core.record(switched.map_err(|e| format!("{e:?}"))?)?;
        std::fs::remove_file(&seen_file)?;
        let seq = core.next_seq()?;
        let next = continue_owner(&parts, &mut core, DEMO, closed.clone(), "go on")?;
        assert!(next.number.starts_with(&format!("owner-{seq}")), "{}", next.number);
        assert_eq!(next, SessionRecord::resume(&closed, next.number.clone()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        let lines: Vec<&str> = seen.lines().collect();
        for flag in [["--resume", "h-latest"], ["--model", "model-o"]] {
            assert!(lines.windows(2).any(|pair| pair == flag), "{flag:?}: {seen}");
        }
        assert!(seen.contains("go on"), "{seen}");
        let mut newest = core.events_after(0).iter().rev().map(|r| r.event());
        let created = newest.find(|e| e.kind == "session_created");
        let data = created.and_then(|e| e.data.as_ref()).ok_or("no session record")?;
        assert_eq!(data["resumes"], json!(closed.number));
        std::fs::remove_file(&seen_file)?;
        let edits = NewSession {
            permissions: Permissions::AcceptEdits,
            ..asked.clone()
        };
        let fresh = launch_owner(&parts, &mut core, DEMO, edits, "start anew")?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        let lines: Vec<&str> = seen.lines().collect();
        let flag = ["--permission-mode", "acceptEdits"];
        assert!(lines.windows(2).any(|pair| pair == flag), "{seen}");
        assert_eq!(
            (fresh.system.name.as_str(), fresh.system.package_version.as_str()),
            ("other", "7")
        );
        let bypass = NewSession {
            permissions: Permissions::Bypass,
            ..asked
        };
        let trunk = OwnerProject {
            main_branch: "trunk",
            ..DEMO
        };
        let events = core.events_after(0);
        let mut prepared = prepare(&parts, events, trunk, bypass, "look", None, None)?;
        assert_eq!(prepared.program, parts.claude);
        assert_eq!(prepared.folder.as_deref(), Some(folder.as_path()));
        let push = Incoming::HookCallback {
            request_id: "q".into(),
            callback_id: "write_guard".into(),
            input: json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
                "tool_input": {"command": "git push origin trunk"}}),
        };
        let answer = (prepared.rule)(&push);
        assert!(
            matches!(&answer, Some(Answer::HookDeny(why)) if why.contains("'trunk'")),
            "{answer:?}"
        );
        Ok(())
    }

    #[test]
    fn an_owner_session_gets_its_system_and_plan_here_and_over_ssh() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("ownergift")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let part = |id: &str, body: &str| json!({"id": id, "description": "d", "location": "l", "body": body});
        let hook = json!({"part": part("guard", "run-the-hook"), "moment": "before_action",
            "action": "run_command", "enabled": true, "class": "quality", "topic": "other"});
        let content = json!({"name": "demo", "logic": "l", "steps": [], "rules": [part("english", "write English")],
            "utilities": [], "hooks": [hook], "watchers": [], "counters": [], "plan_template": "t",
            "package": {"version": 1, "elements": [], "docs": []}});
        let stored = json!({"seq": 0, "kind": "system_created", "project": "demo",
            "who": {"role": "center", "session": "s1"}, "data": {"system": "demo", "content": content}});
        core.record(serde_json::from_value::<Event>(stored)?)?;
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: "claude".into(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let device = crate::remoteclone::tests::Fixture::new("owner-gift", "")
            .remote()
            .device;
        let far = Far { device, os: Os::Linux };
        for (place, far) in [("local", None), (far.device.id.as_str(), Some(&far))] {
            let asked = NewSession {
                device: place.into(),
                folder: folder.to_string_lossy().into_owned(),
                role: Role::Executor,
                model: "model-o".into(),
                effort: Effort::High,
                permissions: Permissions::Default,
                started_by: None,
            };
            let events = core.events_after(0);
            let fresh = prepare(&parts, events, DEMO, asked, "look", None, far)?;
            let mut init = created_event(&fresh.tag.record, "demo");
            init.kind = "session_init".into();
            init.data = json!({"harness_session": "h-1"});
            let seq = core.next_seq()?;
            core.record(init.into_event(seq))?;
            let events = core.events_after(0);
            let (asked, resumed) = continuation(events, fresh.tag.record.clone())?;
            let next = prepare(&parts, events, DEMO, asked, "go on", Some(resumed), far)?;
            for launching in [fresh, next] {
                let args = launching.args.join("\n");
                for part in [
                    "--append-system-prompt",
                    "write English",
                    "wave 1",
                    "--settings",
                    "run-the-hook",
                    "--mcp-config",
                ] {
                    assert!(args.contains(part), "{place}: {part}: {args}");
                }
            }
        }
        Ok(())
    }
}
