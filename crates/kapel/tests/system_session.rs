//! Sessions started through the socket write and change a system a project then uses (R-011, R-012, R-136, R-142).
#![cfg(unix)]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_journal::Event;
use kapel_link::{Action, Link, NewProject, Page, Query};
use kapel_system::connection::{Connection, added_event};
use kapel_wire::systemauthored::session_number;
use kapel_wire::systemword::systems_from_journal;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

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

/// The stand-in claude: on a user message it changes the rule of the system it finds in its folder, else
/// writes the new system there, and ends its turn.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    if [ -f system.json ]; then
        sed 's/first rule/changed rule/' system.json > changed && mv changed system.json
    else
        cp "$0.system" system.json
    fi
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}'
done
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

fn system(name: &str) -> serde_json::Value {
    let part = |id: &str, body: &str| json!({"id": id, "description": "d", "location": "l", "body": body, "roles": ["center"]});
    // A project is registered only from a package that holds an element.
    let guard = json!({"id": "a", "kind": "guard", "class": "quality", "topic": "other", "enabled": true, "text": "x"});
    json!({"name": name, "logic": "l", "steps": [part("step", "a step")], "rules": [part("rule", "first rule")],
        "utilities": [], "hooks": [], "watchers": [], "counters": [], "plan_template": "t",
        "package": {"version": 1, "elements": [guard], "docs": []}})
}

#[test]
fn sessions_started_through_the_socket_write_a_system_and_change_only_it() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-system-session-{}", std::process::id()));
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
    let claude = dir.join("claude");
    // This binary has one test: no other thread starts a process while the script is open for writing.
    std::fs::write(&claude, CLAUDE)?;
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))?;
    std::fs::write(
        dir.join("claude.system"),
        serde_json::to_string_pretty(&system("docs"))?,
    )?;
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let mut core = Core::open(&journal)?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.display().to_string(),
    };
    let seeded = json!({"seq": 0, "kind": "system_created", "project": "sample", "who": {"role": "center", "session": "s1"},
        "data": {"system": "web", "content": system("web")}});
    core.record(serde_json::from_value::<Event>(seeded)?)?;
    core.record(added_event(&Connection {
        name: "conn-a".into(),
        harness: "claude_code".into(),
        login: "work".into(),
        device: "local".into(),
    }))?;
    let chosen = dir.join("chosen");
    std::fs::create_dir_all(&chosen)?;
    let mut driver = build_driver(&mut core, options)?;
    // The first turn does the restart recovery: it runs before the owner starts a session.
    assert!(driver.turn(&mut core).iter().all(Result::is_ok));
    let live = pages(Some(&driver));
    let stop = Arc::new(AtomicBool::new(false));
    let (path, stopped) = (socket.clone(), stop.clone());
    let every = Duration::from_millis(20);
    let served = std::thread::spawn(move || serve_loop(core, &path, stopped, every, Some(driver), live));

    let mut link = CoreLink::new(socket, LIMIT);
    // The socket appears only once the serving thread has bound it.
    wait_for("the socket", || link.page(&Query::Notifications).is_ok())?;
    let action = Action::StartSystemSession {
        system: None,
        instruction: "a system for docs".into(),
    };
    let done = link.act(&action).map_err(|e| format!("{e:?}"))?;
    let number = session_number(done.seq.ok_or("no request seq")?);
    wait_for(
        "the new system",
        || matches!(link.page(&Query::Systems), Ok(Page::Systems(rows)) if rows.iter().any(|row| row.name == "docs")),
    )?;

    let action = Action::StartSystemSession {
        system: Some("docs".into()),
        instruction: "change the rule".into(),
    };
    let done = link.act(&action).map_err(|e| format!("{e:?}"))?;
    let second = session_number(done.seq.ok_or("no second request seq")?);
    let docs = Query::System { name: "docs".into() };
    wait_for("the changed system", || {
        matches!(link.page(&docs), Ok(Page::System(page))
            if page.history.iter().any(|record| record.session.as_deref() == Some(second.as_str())))
    })?;

    let page = link.page(&Query::NewProjectChoices).map_err(|e| format!("{e:?}"))?;
    assert!(
        matches!(&page, Page::NewProjectChoices(choices) if choices.systems.iter().any(|name| name == "docs")),
        "{page:?}"
    );
    let project = NewProject {
        name: "fresh".into(),
        connection: "conn-a".into(),
        device: "local".into(),
        folder: chosen.display().to_string(),
        extra_connections: Vec::new(),
        extra_devices: Vec::new(),
        system: "docs".into(),
        idea: String::new(),
    };
    link.act(&Action::CreateProject { project })
        .map_err(|e| format!("{e:?}"))?;
    // The chosen folder is empty: the stand-in that runs in it leaves its system file there.
    wait_for("the creation session", || chosen.join("system.json").exists())?;

    stop.store(true, SeqCst);
    served.join().map_err(|_| "server thread panicked")??;
    let core = Core::open(&journal)?;
    let mut events = core.events_after(0).iter().map(|r| r.event());
    let created = events
        .find(|e| e.kind == "system_created" && e.data.as_ref().is_some_and(|data| data["system"] == "docs"))
        .ok_or("docs is not created")?;
    assert_eq!(created.who.session.as_deref(), Some(number.as_str()));
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
    let changed = store.get("docs").ok_or("docs is not stored")?.system();
    assert_eq!(changed.rules[0].body, "changed rule");
    let web = store.get("web").ok_or("web is not stored")?.system();
    assert_eq!(serde_json::to_value(web)?, system("web"));
    let of = |kind: &str| {
        let events = core.events_after(0).iter().map(|r| r.event());
        events
            .filter(|e| e.project == "fresh" && e.kind == kind)
            .collect::<Vec<_>>()
    };
    let sessions = of("session_created");
    assert_eq!(sessions.len(), 1);
    let data = sessions[0].data.as_ref().ok_or("no session data")?;
    assert_eq!(data["folder"], chosen.display().to_string());
    assert_eq!(data["system"]["name"], "docs");
    assert!(of("creation_session_failed").is_empty());
    Ok(())
}
