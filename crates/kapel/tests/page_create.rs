//! A project created through the real socket of a served core gets its creation session (R-142).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_journal::Event;
use kapel_link::{Action, Link, LinkError, NewProject, Query};
use kapel_project::connections::project_connections;
use kapel_project::projectfolders::project_folders;
use kapel_system::connection::{Connection, added_event};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

/// A generous upper limit for a loaded machine: every wait ends as soon as its event arrives.
const LIMIT: Duration = Duration::from_secs(120);

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

/// The stand-in claude: writes the folder it runs in to the file `$0.seen`, then reads until its input ends.
const CLAUDE: &str = r#"#!/bin/sh
pwd -P > "$0.part" && mv "$0.part" "$0.seen"
cat > /dev/null
"#;

/// A temp folder that is removed on drop, also after a failed assert.
struct TestDir(PathBuf);

impl Drop for TestDir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) -> R {
    let started = Instant::now();
    while !done() {
        if started.elapsed() > LIMIT {
            return Err(format!("timed out waiting for {what}").into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn create(name: &str, folder: &Path) -> Action {
    Action::CreateProject {
        project: NewProject {
            name: name.into(),
            connection: "conn-a".into(),
            device: "local".into(),
            folder: folder.display().to_string(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        },
    }
}

#[test]
fn a_project_created_through_the_socket_gets_its_creation_session() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-create-{}", std::process::id()));
    let _removed = TestDir(dir.clone());
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", "wave = 1\n"),
        ("reqs.md", "### R-001 One\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    assert!(Command::new("git").args(["init", "-q"]).arg(&repo).status()?.success());
    let (chosen, missing, claude) = (dir.join("chosen"), dir.join("none"), dir.join("claude"));
    std::fs::create_dir_all(&chosen)?;
    // This binary has one test: no other thread starts a process while the script is open for writing.
    std::fs::write(&claude, CLAUDE)?;
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))?;
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let mut core = Core::open(&journal)?;
    let guard = json!({"id": "a", "kind": "guard", "class": "quality", "topic": "other", "enabled": true, "text": "x"});
    let package = json!({"version": 1, "elements": [guard], "docs": []});
    let content = json!({"name": "web", "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
        "watchers": [], "counters": [], "plan_template": "t", "package": package});
    let system = json!({"seq": 0, "kind": "system_created", "project": "sample", "who": {"role": "center", "session": "s1"},
        "data": {"system": "web", "content": content}});
    core.record(serde_json::from_value::<Event>(system)?)?;
    core.record(added_event(&Connection {
        name: "conn-a".into(),
        harness: "claude_code".into(),
        login: "work".into(),
        device: "local".into(),
    }))?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.display().to_string(),
    };
    let mut driver = build_driver(&mut core, options)?;
    // The first turn does the restart recovery, which drops every session the journal holds by then.
    assert!(driver.turn(&mut core).iter().all(Result::is_ok));
    let live = pages(Some(&driver));
    let stop = Arc::new(AtomicBool::new(false));
    let (path, stopped) = (socket.clone(), stop.clone());
    let every = Duration::from_millis(20);
    let served = std::thread::spawn(move || serve_loop(core, &path, stopped, every, Some(driver), live));

    let mut link = CoreLink::new(socket, LIMIT);
    // The socket appears only once the serving thread has bound it.
    wait_for("the socket", || link.page(&Query::Notifications).is_ok())?;
    link.act(&create("fresh", &chosen)).map_err(|e| format!("{e:?}"))?;
    let seen = dir.join("claude.seen");
    wait_for("the creation session", || seen.exists())?;
    assert_eq!(
        Path::new(std::fs::read_to_string(&seen)?.trim_end()),
        chosen.canonicalize()?
    );
    let lost = link.act(&create("lost", &missing));
    assert!(
        matches!(&lost, Err(LinkError::Refused { reason }) if reason.contains("the project was created")),
        "{lost:?}"
    );

    stop.store(true, SeqCst);
    served.join().map_err(|_| "server thread panicked")??;
    let core = Core::open(&journal)?;
    let of = |project: &str, kind: &str| {
        let events = core.events_after(0).iter().map(|r| r.event());
        events
            .filter(|e| e.project == project && e.kind == kind)
            .collect::<Vec<_>>()
    };
    let listed = project_connections("fresh", core.events_after(0)).ok_or("no connections")?;
    assert_eq!(listed.order(), ["conn-a"]);
    let folders = project_folders("fresh", core.events_after(0)).ok_or("no folders")?;
    assert_eq!(folders.primary.folder, chosen.display().to_string());
    let sessions = of("fresh", "session_created");
    assert_eq!(sessions.len(), 1);
    let data = sessions[0].data.as_ref().ok_or("no session data")?;
    assert_eq!(data["folder"], chosen.display().to_string());
    assert!(of("fresh", "creation_session_failed").is_empty());
    assert!(of("lost", "session_created").is_empty());
    let failed = of("lost", "creation_session_failed");
    assert_eq!(failed.len(), 1);
    let reason = failed[0].data.as_ref().and_then(|data| data["reason"].as_str());
    assert!(reason.is_some_and(|r| r.contains("does not exist")), "{reason:?}");
    assert!(!missing.exists());
    Ok(())
}
