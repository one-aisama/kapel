//! The launch of the session that writes a new system: its request, folder and record (R-011, R-005).

use crate::claudeargs::claude_args;
use crate::host::{Launching, Tag};
use crate::localos::local_os;
use crate::pagescreation::{CreationParts, launch_recorded};
use crate::systemprompt::system_prompt;
use kapel_core::core::Core;
use kapel_journal::KAPEL_WIDE;
use kapel_model::Role;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{NewSession, Permissions, StartItem, SystemRef, WorkerRequest};
use kapel_sessions::{author_rules, start_system_author};
use kapel_wire::systemauthored::{request_event, session_number};
use std::path::Path;

/// Records the owner's request and launches the session that answers it, in its own folder under
/// `workshop`. Returns the seq of the request. A change of a stored `system` is not supported yet.
pub fn launch_system_session(
    parts: &CreationParts,
    core: &mut Core,
    workshop: &Path,
    system: Option<&str>,
    instruction: &str,
) -> Result<u64, String> {
    if let Some(name) = system {
        return Err(format!("a session cannot change the stored system {name} yet"));
    }
    let prompt = system_prompt(false, instruction)?;
    let request = request_event(None, instruction);
    let seq = core.record(request).map_err(|e| format!("{e:?}"))?.event().seq;
    let number = session_number(seq);
    let folder = workshop.join(&number);
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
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
            name: "new".into(),
            package_version: "0".into(),
        },
        number,
        inputs: vec![WorkerInput::Task],
        items: vec![StartItem::Rules],
    };
    let started = start_system_author(request, KAPEL_WIDE, prompt).map_err(|refused| refused.error.to_string())?;
    let launch = started.launch(local_os(), author_rules()).map_err(|e| e.to_string())?;
    let record = started.record;
    let launching = Launching {
        tag: Tag {
            record: record.clone(),
            unit: String::new(),
        },
        program: "sh".into(),
        args: claude_args(&record, &parts.claude, &folder, launch.args),
        hooks: launch.hooks,
        rule: launch.rule,
        prompt: started.prompt,
        pin: parts.pin.clone(),
        notes: Default::default(),
    };
    launch_recorded(parts, core, KAPEL_WIDE, launching)?;
    Ok(seq)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::testdir::TestDir;
    use kapel_sessions::Effort;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn a_new_system_session_runs_in_its_folder_and_is_recorded() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-systemsession", "launch")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let claude = dir.join("claude");
        let script = r#"#!/bin/sh
{ pwd -P; while read -r line; do printf '%s\n' "$line"; case "$line" in *'"type":"user"'*) break ;; esac; done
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
        let workshop = dir.join("workshop");
        let before = core.events_after(0).to_vec();
        let refused = launch_system_session(&parts, &mut core, &workshop, Some("web"), "test first");
        assert!(refused.is_err_and(|e| e.contains("web")));
        assert_eq!(core.events_after(0), before);
        assert!(!workshop.exists());
        let seq = launch_system_session(&parts, &mut core, &workshop, None, "a system for docs")?;
        let number = session_number(seq);
        let folder = workshop.join(&number);
        let seen_file = dir.join("claude.seen");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        assert_eq!(
            seen.lines().next().map(Path::new),
            Some(folder.canonicalize()?.as_path())
        );
        assert!(seen.contains("a system for docs"), "{seen}");
        let mut events = core.events_after(seq).iter().map(|r| r.event());
        let event = events
            .find(|e| e.kind == "session_created")
            .ok_or("no session record")?;
        assert_eq!(event.project, KAPEL_WIDE);
        assert_eq!(event.data.as_ref().ok_or("no data")?["number"], number.as_str());
        Ok(())
    }
}
