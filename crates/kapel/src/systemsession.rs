//! The launch of the session that writes a system: its request, folder and record (R-011, R-136, R-005).

use crate::claudeargs::claude_flags;
use crate::host::{Launching, Tag};
use crate::localos::local_os;
use crate::pagescreation::{CreationParts, launch_recorded};
use crate::systemprompt::{FILE, system_prompt};
use kapel_core::core::Core;
use kapel_journal::KAPEL_WIDE;
use kapel_model::Role;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{NewSession, Permissions, StartItem, SystemRef, WorkerRequest};
use kapel_sessions::{author_rules, start_system_author};
use kapel_system::system::System;
use kapel_wire::systemauthored::{request_event, session_number};
use kapel_wire::systemword::systems_from_journal;
use serde_json::json;
use std::path::Path;

/// Records the owner's request and launches the session that answers it, in its own folder under
/// `workshop`; `system` names the stored system to change. Returns the seq of the request. An
/// unknown or archived system is refused with nothing recorded; a launch that fails after the
/// request was recorded is recorded too.
pub fn launch_system_session(
    parts: &CreationParts,
    core: &mut Core,
    workshop: &Path,
    system: Option<&str>,
    instruction: &str,
) -> Result<u64, String> {
    let stored = match system {
        Some(name) => {
            let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
            let entry = store.get(name).ok_or_else(|| format!("there is no system {name}"))?;
            if entry.is_archived() {
                return Err(format!(
                    "system {name} is archived: it stays readable and is not changed"
                ));
            }
            Some(entry.system().clone())
        }
        None => None,
    };
    let request = request_event(system, instruction);
    let seq = core.record(request).map_err(|e| format!("{e:?}"))?.event().seq;
    let number = session_number(seq);
    let folder = workshop.join(&number);
    let launched = launch_in(parts, core, &folder, number.clone(), stored.as_ref(), instruction);
    let Err(reason) = launched else { return Ok(seq) };
    let data = json!({"session": number, "reason": reason});
    let failed = json!({"seq": 0, "kind": "system_session_failed", "project": KAPEL_WIDE,
        "who": {"role": "program"}, "data": data});
    let failed = serde_json::from_value(failed).map_err(|e| format!("{reason}; not recorded: {e}"))?;
    core.record(failed)
        .map_err(|e| format!("{reason}; not recorded: {e:?}"))?;
    Err(reason)
}

/// Prepares the folder of the session, then launches and records it.
fn launch_in(
    parts: &CreationParts,
    core: &mut Core,
    folder: &Path,
    number: String,
    stored: Option<&System>,
    instruction: &str,
) -> Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    if let Some(system) = stored {
        let text = serde_json::to_string_pretty(system).map_err(|e| e.to_string())?;
        std::fs::write(folder.join(FILE), text).map_err(|e| format!("{FILE}: {e}"))?;
    }
    let (name, version) = match stored {
        Some(system) => (system.name.clone(), system.version().0),
        None => ("new".into(), 0),
    };
    let prompt = system_prompt(stored.is_some(), instruction)?;
    let request = WorkerRequest {
        session: NewSession {
            device: "local".into(),
            folder: folder.to_string_lossy().into_owned(),
            role: Role::Center,
            model: parts.model.clone(),
            effort: parts.effort,
            permissions: Permissions::Default,
            started_by: None,
        },
        system: SystemRef {
            name,
            package_version: version.to_string(),
        },
        number,
        inputs: vec![WorkerInput::Task],
        items: vec![StartItem::Rules],
    };
    let started = start_system_author(request, KAPEL_WIDE, prompt).map_err(|refused| refused.error.to_string())?;
    let launch = started.launch(local_os(), author_rules()).map_err(|e| e.to_string())?;
    let record = started.record;
    let launching = Launching {
        folder: Some(folder.to_path_buf()),
        tag: Tag {
            record: record.clone(),
            unit: String::new(),
        },
        program: parts.claude.clone(),
        args: claude_flags(&record, launch.args),
        hooks: launch.hooks,
        rule: launch.rule,
        prompt: started.prompt,
        pin: parts.pin.clone(),
        notes: Default::default(),
    };
    launch_recorded(parts, core, KAPEL_WIDE, launching).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::testdir::TestDir;
    use kapel_journal::Who;
    use kapel_sessions::Effort;
    use kapel_system::record::LifeAuthor;
    use kapel_wire::systemauthored::apply_authored;
    use kapel_wire::systemlife::archive_system;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// The folder and arguments the stand-in noted, then the first user line, once both are written.
    fn noted(seen: &Path, user: &Path) -> std::io::Result<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !std::fs::read_to_string(user).is_ok_and(|line| line.ends_with('\n')) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(std::fs::read_to_string(seen)? + &std::fs::read_to_string(user)?)
    }

    #[test]
    fn a_system_session_runs_in_its_folder_and_a_failed_launch_is_recorded() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-systemsession", "launch")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let user = dir.join("user.line");
        let script = format!("note-args\nread-note\t\"type\":\"user\"\t{}\ndrain\n", user.display());
        let claude = crate::standin::install(&dir, "claude", &script)?;
        let seen_file = PathBuf::from(format!("{}.seen", claude.display()));
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: claude.to_string_lossy().into_owned(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let workshop = dir.join("workshop");
        let before = core.events_after(0).to_vec();
        let refused = launch_system_session(&parts, &mut core, &workshop, Some("web"), "test first");
        assert!(refused.is_err_and(|e| e.contains("web")));
        assert_eq!(core.events_after(0), before);
        assert!(!workshop.exists());
        let seq = launch_system_session(&parts, &mut core, &workshop, None, "a system for docs")?;
        let number = session_number(seq);
        let folder = workshop.join(&number);
        let seen = noted(&seen_file, &user)?;
        // Both sides canonical: on Windows only the canonical form has the long-path prefix.
        let ran_in = Path::new(seen.lines().next().ok_or("nothing noted")?).canonicalize()?;
        assert_eq!(ran_in, folder.canonicalize()?);
        assert!(seen.contains("a system for docs"), "{seen}");
        let mut events = core.events_after(seq).iter().map(|r| r.event());
        let event = events
            .find(|e| e.kind == "session_created")
            .ok_or("no session record")?;
        assert_eq!(event.project, KAPEL_WIDE);
        assert_eq!(event.data.as_ref().ok_or("no data")?["number"], number.as_str());
        assert!(!folder.join(FILE).exists());
        let prompt = system_prompt(false, "")?;
        let (_, example) = prompt.split_once("An example of the shape:\n").ok_or("no example")?;
        apply_authored(&mut core, &number, None, example)?;
        let changed = launch_system_session(&parts, &mut core, &workshop, Some("example"), "test first")?;
        let number = session_number(changed);
        let text = std::fs::read_to_string(workshop.join(&number).join(FILE))?;
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let current = store.get("example").ok_or("not stored")?.system();
        assert_eq!(&serde_json::from_str::<System>(&text)?, current);
        assert_eq!(text, serde_json::to_string_pretty(current)?);
        let mut events = core.events_after(changed).iter().map(|r| r.event());
        let event = events
            .find(|e| e.kind == "session_created")
            .ok_or("no session record")?;
        let data = event.data.as_ref().ok_or("no data")?;
        let version = current.version().0.to_string();
        assert_eq!(data["system"], json!({"name": "example", "package_version": version}));
        let blocked = launch_system_session(&parts, &mut core, &claude, None, "a system for docs");
        let Err(reason) = blocked else {
            return Err("launched under a file".into());
        };
        let event = core.events_after(0).last().ok_or("no event")?.event();
        assert_eq!(
            (event.kind.as_str(), event.project.as_str()),
            ("system_session_failed", KAPEL_WIDE)
        );
        assert_eq!(event.who.role, Role::Program);
        let asked = core.events_after(0).iter().rev().nth(1).ok_or("no request")?.event();
        let expected = json!({"session": session_number(asked.seq), "reason": reason});
        assert_eq!(event.data.as_ref(), Some(&expected));
        Ok(())
    }

    #[test]
    fn an_archived_or_unknown_system_is_refused_with_nothing_recorded() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-systemsession", "archived")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let prompt = system_prompt(false, "")?;
        let (_, example) = prompt.split_once("An example of the shape:\n").ok_or("no example")?;
        apply_authored(&mut core, "1", None, example)?;
        let owner = LifeAuthor::new(Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        });
        let owner = owner.map_err(|e| format!("{e:?}"))?;
        archive_system(&mut core, KAPEL_WIDE, "example", &owner).map_err(|e| format!("{e:?}"))?;
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: "claude".into(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let workshop = dir.join("workshop");
        let before = core.events_after(0).to_vec();
        for (name, why) in [("example", "system example is archived"), ("web", "no system web")] {
            let refused = launch_system_session(&parts, &mut core, &workshop, Some(name), "test first");
            assert!(refused.as_ref().is_err_and(|e| e.contains(why)), "{refused:?}");
        }
        assert_eq!(core.events_after(0), before);
        assert!(!workshop.exists());
        Ok(())
    }
}
