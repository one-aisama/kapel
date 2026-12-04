//! The owner reads a new session's conversation through the real socket of a served core (R-125).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_link::{Action, Conversation, ConversationEntry, Link, Page, Query};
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

/// The stand-in claude: answers a user message with an init, then keeps reading, so its turn stays open.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in
        *'"type":"user"'*)
            printf '%s\n' '{"type":"system","subtype":"init","session_id":"h-1","model":"m1","capabilities":[]}' ;;
    esac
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
        if started.elapsed() > Duration::from_secs(10) {
            return Err(format!("timed out waiting for {what}").into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// Reads the conversation of `session` until `done` holds for it.
fn read_until(
    link: &mut CoreLink,
    session: &str,
    done: impl Fn(&Conversation) -> bool,
) -> Result<Conversation, Box<dyn std::error::Error>> {
    let query = Query::Conversation {
        session: session.into(),
        before: None,
        limit: 50,
    };
    let mut last = None;
    let waited = wait_for("the conversation", || {
        if let Ok(Page::Conversation(talk)) = link.page(&query) {
            last = Some(talk);
        }
        last.as_ref().is_some_and(&done)
    });
    waited.map_err(|why| format!("{why}: {last:?}"))?;
    Ok(last.ok_or("no conversation")?)
}

#[test]
fn a_new_session_shows_the_owner_prompt_through_the_socket() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-conversation-{}", std::process::id()));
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

    let mut link = CoreLink::new(socket, Duration::from_secs(5));
    // The socket appears only once the serving thread has bound it.
    wait_for("the socket", || link.page(&Query::Notifications).is_ok())?;
    link.act(&Action::NewSession {
        project: "sample".into(),
        device: "local".into(),
        folder: chosen.display().to_string(),
        role: "center".into(),
        model: "model-o".into(),
        effort: "high".into(),
        permissions: "default".into(),
        message: "look at the tests".into(),
    })
    .map_err(|e| format!("{e:?}"))?;
    let project = "sample".to_string();
    let Ok(Page::ProjectSessions(page)) = link.page(&Query::ProjectSessions { project }) else {
        return Err("no sessions page".into());
    };
    let mut numbers = page.active.iter().map(|node| node.number.clone());
    let number = numbers.find(|n| n.starts_with("owner-")).ok_or("no owner session")?;

    let prompted = |talk: &Conversation| matches!(talk.entries.first(), Some(ConversationEntry::Owner { text }) if text.contains("look at the tests"));
    let talk = read_until(&mut link, &number, prompted)?;
    assert!(talk.open && talk.busy, "{talk:?}");

    stop.store(true, SeqCst);
    served.join().map_err(|_| "server thread panicked")??;
    Ok(())
}
