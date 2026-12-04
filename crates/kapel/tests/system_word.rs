//! A session started through the socket loosens a security element of a system only by the owner's word (R-088, R-021).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_journal::{Event, Recorded};
use kapel_link::{Action, Link, NotificationKind, Page, Query, Reply};
use kapel_model::Role;
use kapel_wire::systemauthored::session_number;
use kapel_wire::systemword::systems_from_journal;
use kapel_word::{OwnerWord, Verdict};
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

/// The stand-in claude: on a user message it switches off the element of the system in its folder and ends its turn.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    sed 's/"enabled": *true/"enabled": false/' system.json > changed && mv changed system.json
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

/// The record that seeds a stored system with one switched-on security element.
fn seeded(name: &str) -> serde_json::Result<Event> {
    let guard = json!({"id": "secrets", "kind": "guard", "class": "security", "topic": "secrets", "enabled": true, "text": "x"});
    let content = json!({"name": name, "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
        "watchers": [], "counters": [], "plan_template": "t",
        "package": {"version": 1, "elements": [guard], "docs": []}});
    serde_json::from_value(json!({"seq": 0, "kind": "system_created", "project": "sample",
        "who": {"role": "center", "session": "s1"}, "data": {"system": name, "content": content}}))
}

/// Has a session change the system, sees it unchanged beside the waiting security notification and answers it.
/// Returns the session number.
fn asked_and_answered(link: &mut CoreLink, system: &str, reply: Reply) -> R<String> {
    let query = Query::System { name: system.into() };
    let before = link.page(&query).map_err(|e| format!("{e:?}"))?;
    let action = Action::StartSystemSession {
        system: Some(system.into()),
        instruction: "switch the guard off".into(),
    };
    let done = link.act(&action).map_err(|e| format!("{e:?}"))?;
    let number = session_number(done.seq.ok_or("no request seq")?);
    let id = format!("inbox/system-word/{number}");
    wait_for("the security notification", || {
        matches!(link.page(&Query::Notifications), Ok(Page::Notifications(items))
            if items.iter().any(|item| item.id == id && item.kind == NotificationKind::Security))
    })?;
    assert_eq!(link.page(&query).map_err(|e| format!("{e:?}"))?, before);
    let action = Action::Answer {
        notification: id,
        reply,
    };
    link.act(&action).map_err(|e| format!("{e:?}"))?;
    Ok(number)
}

#[test]
fn a_session_loosens_a_security_element_only_by_the_owners_word() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-system-word-{}", std::process::id()));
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
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let mut core = Core::open(&journal)?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.display().to_string(),
    };
    for name in ["web", "ops"] {
        core.record(seeded(name)?)?;
    }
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
    let yes = asked_and_answered(&mut link, "web", Reply::Yes { text: "yes".into() })?;
    let no = asked_and_answered(
        &mut link,
        "ops",
        Reply::No {
            reason: "keep it".into(),
        },
    )?;

    stop.store(true, SeqCst);
    served.join().map_err(|_| "server thread panicked")??;
    let core = Core::open(&journal)?;
    let events: Vec<&Event> = core.events_after(0).iter().map(Recorded::event).collect();
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
    for (name, enabled) in [("web", false), ("ops", true)] {
        let system = store.get(name).ok_or("a system is not stored")?.system();
        assert_eq!(system.package.elements[0].enabled, enabled, "{name}");
    }
    let changes: Vec<_> = events.iter().filter(|e| e.kind == "system_changed").collect();
    let [change] = changes.as_slice() else {
        return Err(format!("not one system change: {changes:?}").into());
    };
    let data = change.data.as_ref().ok_or("no change data")?;
    assert_eq!(data["system"], "web");
    assert_eq!(change.who.session.as_deref(), Some(yes.as_str()));
    let cited = data["owner_word"].as_str().ok_or("the change cites no word")?;
    let word = events.iter().find(|e| format!("J-{}", e.seq) == cited);
    let word = word.ok_or("the cited record is missing")?;
    assert_eq!((word.kind.as_str(), word.who.role), ("owner_word", Role::Owner));
    let said: OwnerWord = serde_json::from_value(word.data.clone().ok_or("no word data")?)?;
    assert_eq!(
        (said.verdict, said.subject.target.as_str()),
        (Some(Verdict::Yes), "web")
    );
    assert!(events.iter().any(|e| {
        e.kind == "system_session_failed"
            && e.data
                .as_ref()
                .is_some_and(|data| data["session"] == no.as_str() && data["reason"] == "the owner said no")
    }));
    Ok(())
}
