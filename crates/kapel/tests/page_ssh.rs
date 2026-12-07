//! A project on an ssh device gets its creation session and lists outside sessions through a served core (R-142, R-009).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_journal::Event;
use kapel_link::{Action, Link, NewProject, Page, Query};
use kapel_system::connection::{Connection, added_event};
use kapel_system::envlink::{LinkKind, link_event};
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

/// The stand-in claude: lists the file `$0.listing` for `agents --json`; otherwise writes the folder it runs
/// in to the file `$0.seen`, then reads until its input ends.
const CLAUDE: &str = r#"#!/bin/sh
[ "$*" = 'agents --json' ] && exec cat "$0.listing"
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

#[test]
fn a_project_on_an_ssh_device_gets_its_creation_session_and_lists_the_outside_session() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-ssh-{}", std::process::id()));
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
    let (chosen, claude, ssh) = (dir.join("chosen"), dir.join("claude"), dir.join("ssh"));
    std::fs::create_dir_all(&chosen)?;
    let listing = json!([{"sessionId": "h-other", "cwd": chosen, "kind": "interactive", "startedAt": 1,
        "pid": 10, "name": "fix"}]);
    std::fs::write(dir.join("claude.listing"), listing.to_string())?;
    // The stand-in ssh runs its last argument here; the `claude` found on its PATH is the stand-in.
    let stand_ssh = format!(
        "#!/bin/sh\nfor last; do :; done\nHOME='{0}' PATH='{0}':\"$PATH\" exec sh -c \"$last\"\n",
        dir.display()
    );
    // This binary has one test: no other thread starts a process while a script is open for writing.
    for (path, script) in [(&claude, CLAUDE), (&ssh, stand_ssh.as_str())] {
        std::fs::write(path, script)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    let config_text = format!(
        "usage_assumed_percent = 10\n[[ssh_device]]\nid = 'far'\nuser = 'someone'\naddress = 'host'\n\
         key = '/test-key'\nroot = '{}'\nprojects = []\nenv_version = '1'\nssh = '{}'\n",
        dir.display(),
        ssh.display()
    );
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
        device: "far".into(),
    }))?;
    core.record(link_event(LinkKind::Connected, "claude_code"))?;
    let options = ServeOptions {
        project: repo,
        config_text,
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
    let create = Action::CreateProject {
        project: NewProject {
            name: "fresh".into(),
            connection: "conn-a".into(),
            device: "far".into(),
            folder: chosen.display().to_string(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        },
    };
    link.act(&create).map_err(|e| format!("{e:?}"))?;
    let seen = dir.join("claude.seen");
    wait_for("the creation session", || seen.exists())?;
    assert_eq!(
        Path::new(std::fs::read_to_string(&seen)?.trim_end()),
        chosen.canonicalize()?
    );
    let page = link.page(&Query::OutsideSessions).map_err(|e| format!("{e:?}"))?;
    let Page::Sessions(all) = page else {
        return Err(format!("not the sessions page: {page:?}").into());
    };
    let sessions = all.iter().find(|s| s.project == "fresh").ok_or("no project")?;
    assert_eq!(sessions.outside, [format!("fix in {} on far", chosen.display())]);

    stop.store(true, SeqCst);
    served.join().map_err(|_| "server thread panicked")??;
    let core = Core::open(&journal)?;
    let events = core.events_after(0).iter().map(|r| r.event());
    let events: Vec<_> = events.filter(|e| e.project == "fresh").collect();
    let created: Vec<_> = events.iter().filter(|e| e.kind == "session_created").collect();
    assert_eq!(created.len(), 1);
    let data = created[0].data.as_ref().ok_or("no session data")?;
    assert_eq!(data["device"], "far");
    assert_eq!(data["folder"], chosen.display().to_string());
    Ok(())
}
