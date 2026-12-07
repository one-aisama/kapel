//! The project sessions page of a served core lists the sessions started outside Kapel apart (R-009, R-139).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel::wire_register::register_event;
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_journal::Who;
use kapel_link::{Link, Page, Query};
use kapel_project::card::ProjectKind;
use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, SystemRef, created_event};
use serde_json::json;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

/// The upper limit of every wait and client timeout here; generous for a loaded machine.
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

#[test]
fn the_sessions_page_lists_only_the_outside_session_apart() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-outside-{}", std::process::id()));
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

    // The stand-in claude lists a session of the journal and one from outside, both in the project folder.
    let session = |id: &str, name: &str| json!({"sessionId": id, "cwd": repo, "kind": "interactive", "startedAt": 1, "pid": 10, "name": name});
    let listing = json!([session("h-own", "mine"), session("h-other", "fix")]);
    let script = format!("#!/bin/sh\n[ \"$*\" = 'agents --json' ] && echo '{listing}'\n");
    let claude = dir.join("claude");
    // A child writes the program: a file this process wrote may be busy while it is forked.
    let write = "printf %s \"$1\" > \"$0\" && chmod 755 \"$0\"";
    let written = Command::new("sh")
        .args(["-c", write])
        .arg(&claude)
        .arg(script)
        .status()?;
    assert!(written.success());

    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let mut core = Core::open(&journal)?;
    let options = ServeOptions {
        project: repo.clone(),
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let driver = build_driver(&mut core, options)?;
    let new = NewSession {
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
    let record = SessionRecord::new(new, system, "7".into())?;
    kapel_wire::session::record_created(&mut core, &record, "sample")?;
    let mut init = created_event(&record, "sample");
    init.kind = "session_init".into();
    init.data = json!({"harness_session": "h-own"});
    core.record(init.into_event(0))?;
    // A second project of the same journal, which this core does not serve.
    let who = Who {
        role: kapel_model::Role::Program,
        session: None,
        env: None,
        model: None,
    };
    let (_, other) = register_event(core.events_after(0), "other", ProjectKind::Existing, who)?.ok_or("registered")?;
    core.record(other)?;

    let live = pages(Some(&driver));
    let stop = Arc::new(AtomicBool::new(false));
    let (path, stopped) = (socket.clone(), stop.clone());
    let every = Duration::from_millis(20);
    let server = std::thread::spawn(move || serve_loop(core, &path, stopped, every, Some(driver), live));
    let mut link = CoreLink::new(socket, LIMIT);
    let mut outside = |project: &str| match link.page(&Query::OutsideSessions) {
        Ok(Page::Sessions(all)) => {
            let found = all.into_iter().find(|sessions| sessions.project == project);
            found.map(|sessions| sessions.outside).ok_or("no project".to_string())
        }
        other => Err(format!("{other:?}")),
    };
    let started = Instant::now();
    let mut served = outside("sample");
    while served.is_err() && started.elapsed() < LIMIT {
        std::thread::sleep(Duration::from_millis(10));
        served = outside("sample");
    }
    let unserved = outside("other");
    stop.store(true, SeqCst);
    server.join().map_err(|_| "server thread panicked")??;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(served?, [format!("fix in {}", repo.display())]);
    assert_eq!(unserved?, Vec::<String>::new());
    Ok(())
}
