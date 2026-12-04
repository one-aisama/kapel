//! The owner creates a session and continues it through the real socket of a served core (R-004).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_link::{Action, FinishedSession, Link, Page, Query};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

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

/// The stand-in claude: keeps the id it is told to resume in `$0.resumed`, answers a user message with an init
/// and a result, then reads until its input ends.
const CLAUDE: &str = r#"#!/bin/sh
while [ $# -gt 0 ]; do
    [ "$1" = --resume ] && printf '%s' "$2" > "$0.resumed"
    shift
done
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"h-1","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"h-1","result":"done"}'
done
"#;

/// Guards against a hang, not speed limits: a loaded machine takes many seconds to start the processes.
const WAIT: Duration = Duration::from_secs(120);
const LINK: Duration = Duration::from_secs(60);

/// A temp folder that is removed on drop, also after a failed assert.
struct TestDir(PathBuf);

impl Drop for TestDir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Looks until `look` is satisfied; its error says what it saw, and the last one is reported on a timeout.
fn wait_for(what: &str, mut look: impl FnMut() -> Result<(), String>) -> R {
    let started = Instant::now();
    while let Err(saw) = look() {
        if started.elapsed() > WAIT {
            return Err(format!("timed out waiting for {what}; last seen: {saw}").into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// The owner's sessions in the journal of finished sessions of the project page, newest first.
fn finished(link: &mut CoreLink) -> Result<Vec<FinishedSession>, String> {
    let project = "sample".to_string();
    match link.page(&Query::ProjectSessions { project }) {
        Ok(Page::ProjectSessions(mut page)) => {
            page.finished.retain(|session| session.number.starts_with("owner-"));
            Ok(page.finished)
        }
        other => Err(format!("{other:?}")),
    }
}

/// Satisfied once exactly `count` owner sessions have finished.
fn has_finished(link: &mut CoreLink, count: usize) -> Result<(), String> {
    let seen = finished(link)?;
    if seen.len() == count {
        Ok(())
    } else {
        Err(format!("{seen:?}"))
    }
}

#[test]
fn the_owner_creates_a_session_and_continues_it_through_the_socket() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-session-{}", std::process::id()));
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

    let mut link = CoreLink::new(socket, LINK);
    // The socket appears only once the serving thread has bound it.
    wait_for("the socket", || {
        let answer = link.page(&Query::Notifications);
        answer.map(drop).map_err(|e| format!("{e:?}"))
    })?;
    let folder = chosen.display().to_string();
    link.act(&Action::NewSession {
        project: "sample".into(),
        device: "local".into(),
        folder: folder.clone(),
        role: "executor".into(),
        model: "model-o".into(),
        effort: "high".into(),
        permissions: "plan".into(),
        message: "look at the tests".into(),
    })
    .map_err(|e| format!("{e:?}"))?;
    wait_for("the first session to finish", || has_finished(&mut link, 1))?;
    let first = finished(&mut link)?.pop().ok_or("no finished session")?;
    let shown = &first.details;
    assert_eq!(
        [&shown.device, &shown.folder, &shown.role, &shown.model],
        ["local", folder.as_str(), "executor", "model-o"]
    );
    assert_eq!([&shown.effort, &shown.permissions], ["high", "plan"]);
    assert_eq!(first.ended, "finished");
    let resumed = dir.join("claude.resumed");
    assert!(!resumed.exists());
    link.act(&Action::ContinueSession {
        number: first.number.clone(),
        message: "go on".into(),
    })
    .map_err(|e| format!("{e:?}"))?;
    wait_for("the second session to finish", || has_finished(&mut link, 2))?;
    let both = finished(&mut link)?;
    let [second, earlier] = both.as_slice() else {
        return Err(format!("not two finished sessions: {both:?}").into());
    };
    assert_ne!(second.number, first.number);
    assert_eq!(earlier, &first);
    assert_eq!((&second.details, second.ended.as_str()), (&first.details, "finished"));
    assert_eq!(std::fs::read_to_string(&resumed)?, "h-1");

    stop.store(true, SeqCst);
    served.join().map_err(|_| "server thread panicked")??;
    let core = Core::open(&journal)?;
    let mut events = core.events_after(0).iter().map(|r| r.event());
    let created = events.find(|e| e.kind == "session_created" && e.who.session.as_deref() == Some(&second.number));
    let data = created.and_then(|e| e.data.as_ref()).ok_or("no session record")?;
    assert_eq!(data["resumes"], first.number.as_str());
    Ok(())
}
