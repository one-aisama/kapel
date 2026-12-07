//! The owner's answer over the client link reaches a hosted session that asked for a permission (R-124, R-139).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::host::{Launching, Tag};
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_claude::outgoing::allow_tool;
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_link::{Action, Link, LinkError, Page, Query, Reply};
use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, SystemRef};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::thread::JoinHandle;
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

/// The stand-in claude: asks to use a tool on the user message and writes each answer it gets to the file `$0`.
const CLAUDE: &str = r#"while read -r line; do case "$line" in
    *'"type":"user"'*)
        echo '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
        echo '{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}' ;;
    *'"type":"control_response"'*) printf '%s\n' "$line" >> "$0" ;;
esac; done"#;

/// The serving thread and its temp folder; both go away also after a failed assert.
struct Served {
    dir: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<std::io::Result<()>>>,
}

impl Served {
    fn end(&mut self) -> R {
        self.stop.store(true, SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().map_err(|_| "server thread panicked")??;
        }
        Ok(())
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        // A failed test already reports its own error.
        drop(self.end());
        drop(std::fs::remove_dir_all(&self.dir));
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

#[test]
fn the_owners_allow_reaches_the_session_once() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-owner-answer-{}", std::process::id()));
    let mut served = Served {
        dir: dir.clone(),
        stop: Arc::new(AtomicBool::new(false)),
        thread: None,
    };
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
    let (journal, socket, got) = (dir.join("j.jsonl"), dir.join("s.sock"), dir.join("got"));
    let mut core = Core::open(&journal)?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: "claude".into(),
    };
    // The plan has no unit: the driver starts nothing, and its feed journals what the hosted session shows.
    let mut driver = build_driver(&mut core, options)?;
    // The first turn does the restart recovery, which drops every session the journal holds by then.
    assert!(driver.turn(&mut core).iter().all(Result::is_ok));
    let session = NewSession {
        device: "local".into(),
        folder: "f".into(),
        role: kapel_model::Role::Executor,
        model: "m1".into(),
        effort: Effort::Low,
        permissions: Permissions::Default,
        started_by: None,
    };
    let system = SystemRef {
        name: "sample".into(),
        package_version: "1".into(),
    };
    let record = SessionRecord::new(session, system, "7".into())?;
    kapel_wire::session::record_created(&mut core, &record, "sample")?;
    // The built-in rules answer every tool, so this session's rule leaves the request to the owner.
    driver.host().ok_or("no session host")?.launch(Launching {
        folder: None,
        tag: Tag {
            record,
            unit: "U-1".into(),
        },
        program: "sh".into(),
        args: vec!["-c".into(), CLAUDE.into(), got.to_string_lossy().into_owned()],
        hooks: Vec::new(),
        rule: Box::new(|_| None),
        prompt: "go".into(),
        pin: None,
        notes: Default::default(),
    })?;
    let live = pages(Some(&driver));
    let (path, stop) = (socket.clone(), served.stop.clone());
    let every = Duration::from_millis(20);
    served.thread = Some(std::thread::spawn(move || {
        serve_loop(core, &path, stop, every, Some(driver), live)
    }));

    let mut link = CoreLink::new(socket, LIMIT);
    wait_for(
        "the notification",
        || matches!(link.page(&Query::Notifications), Ok(Page::Notifications(n)) if n.iter().any(|n| n.id == "session/7")),
    )?;
    let answer = Action::Answer {
        notification: "session/7".into(),
        reply: Reply::Allow,
    };
    let done = link.act(&answer);
    assert!(done.is_ok(), "{done:?}");
    let received = || std::fs::read_to_string(&got).unwrap_or_default();
    wait_for("the answer in the session", || received().ends_with('\n'))?;
    let allow: Value = serde_json::from_str(&allow_tool("q1", &json!({"command": "ls"})))?;
    assert_eq!(serde_json::from_str::<Value>(&received())?, allow);
    let again = link.act(&answer);
    assert!(matches!(again, Err(LinkError::Refused { .. })), "{again:?}");

    served.end()?;
    // The session has ended with the server: the file holds all it ever received.
    assert_eq!(received().lines().count(), 1);
    let core = Core::open(&journal)?;
    let mut events = core.events_after(0).iter().map(|r| r.event());
    assert!(events.any(|e| e.kind == "permission_answered" && e.who.session.as_deref() == Some("7")));
    Ok(())
}
