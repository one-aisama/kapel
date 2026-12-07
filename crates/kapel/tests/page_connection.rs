//! A connection added through the real socket of a served core serves a new project (R-140, R-142, R-125).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_journal::Event;
use kapel_link::{Action, Link, NewProject, NewProjectChoices, Page, Query};
use kapel_model::Role;
use kapel_project::connections::project_connections;
use kapel_system::connection::{ADDED, Connections};
use kapel_system::envlink::{LinkKind, link_event};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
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

/// The stand-in claude: marks its start in the file `$0.seen`, then reads until its input ends.
const CLAUDE: &str = r#"#!/bin/sh
: > "$0.seen"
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

fn choices(link: &mut CoreLink) -> Result<NewProjectChoices, Box<dyn std::error::Error>> {
    match link.page(&Query::NewProjectChoices) {
        Ok(Page::NewProjectChoices(choices)) => Ok(choices),
        other => Err(format!("no choices page: {other:?}").into()),
    }
}

#[test]
fn a_connection_added_through_the_socket_serves_a_new_project() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-connection-{}", std::process::id()));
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
    let (chosen, claude) = (dir.join("chosen"), dir.join("claude"));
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
    // With this history the program leaves the environment unconnected at its start: the owner connects it.
    for kind in [LinkKind::Connected, LinkKind::Disconnected] {
        core.record(link_event(kind, "claude_code"))?;
    }
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.display().to_string(),
    };
    let mut driver = build_driver(&mut core, options)?;
    // The first turn does the restart recovery, which drops every session the journal holds by then.
    assert!(driver.turn(&mut core).iter().all(Result::is_ok));
    assert!(Connections::from_events(core.events_after(0)).list().is_empty());
    let live = pages(Some(&driver));
    let stop = Arc::new(AtomicBool::new(false));
    let (path, stopped) = (socket.clone(), stop.clone());
    let every = Duration::from_millis(20);
    let served = std::thread::spawn(move || serve_loop(core, &path, stopped, every, Some(driver), live));

    let mut link = CoreLink::new(socket, LIMIT);
    // The socket appears only once the serving thread has bound it.
    wait_for("the socket", || link.page(&Query::Notifications).is_ok())?;
    let environment = || "claude_code".to_string();
    let added = link
        .act(&Action::AddConnection {
            name: "main".into(),
            harness: environment(),
            login: "work".into(),
            device: "local".into(),
        })
        .map_err(|e| format!("{e:?}"))?;
    assert!(choices(&mut link)?.connections.is_empty());
    link.act(&Action::ConnectEnvironment { name: environment() })
        .map_err(|e| format!("{e:?}"))?;
    let offered = choices(&mut link)?;
    let names: Vec<&str> = offered.connections.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, ["main"]);
    assert!(offered.devices.iter().any(|row| row.id == "local"), "{offered:?}");
    assert_eq!(offered.systems, ["web"]);
    let project = NewProject {
        name: "fresh".into(),
        connection: "main".into(),
        device: "local".into(),
        folder: chosen.display().to_string(),
        extra_connections: Vec::new(),
        extra_devices: Vec::new(),
        system: "web".into(),
        idea: String::new(),
    };
    link.act(&Action::CreateProject { project })
        .map_err(|e| format!("{e:?}"))?;
    let seen = dir.join("claude.seen");
    wait_for("the creation session", || seen.exists())?;

    stop.store(true, SeqCst);
    served.join().map_err(|_| "server thread panicked")??;
    let core = Core::open(&journal)?;
    let events = || core.events_after(0).iter().map(|r| r.event());
    let records: Vec<&Event> = events().filter(|e| e.kind == ADDED).collect();
    assert_eq!(records.len(), 1);
    assert_eq!((records[0].who.role, Some(records[0].seq)), (Role::Owner, added.seq));
    let listed = project_connections("fresh", core.events_after(0)).ok_or("no connections")?;
    assert_eq!(listed.order(), ["main"]);
    let of_fresh = |kind: &str| events().filter(|e| e.project == "fresh" && e.kind == kind).count();
    assert_eq!(
        (of_fresh("session_created"), of_fresh("creation_session_failed")),
        (1, 0)
    );
    Ok(())
}
