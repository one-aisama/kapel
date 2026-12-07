//! A slow ssh folder creation or creation session start of a served core does not hold up the pages of other clients (R-010, R-142).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_journal::Event;
use kapel_link::{Action, Done, Link, LinkError, NewProject, Query};
use kapel_system::connection::{Connection, added_event};
use serde_json::json;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

/// An upper limit for a slow machine: every wait under it ends on its event.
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

/// The stand-in claude: reads until its input is closed, so no line of the host meets a broken pipe.
const CLAUDE: &str = "#!/bin/sh\nexec cat > /dev/null\n";

#[test]
fn another_page_is_answered_while_a_slow_ssh_action_waits() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-slow-actions-{}", std::process::id()));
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
    let root = dir.join("root");
    std::fs::create_dir_all(&root)?;
    // The stand-in ssh notes that it was asked, waits for the release file, then runs the command here with
    // this folder as the home and first on PATH; a command that names the unreachable folder ends as ssh does
    // without a connection.
    let (ssh, asked, release) = (dir.join("ssh"), dir.join("asked"), dir.join("release"));
    let script = format!(
        "#!/bin/sh\nfor last; do :; done\n: > '{0}'\nwhile [ -d '{1}' ] && [ ! -e '{2}' ]; do sleep 0.05; done\ncase \"$last\" in *unreachable-folder*) exit 255 ;; esac\nHOME='{1}' PATH='{1}':\"$PATH\" exec sh -c \"$last\"\n",
        asked.display(),
        dir.display(),
        release.display()
    );
    let claude = dir.join("claude");
    // A child writes the programs: a file this process wrote may be busy while it is forked.
    let write = "printf %s \"$1\" > \"$0\" && chmod 755 \"$0\"";
    for (program, text) in [(&ssh, script.as_str()), (&claude, CLAUDE)] {
        let written = Command::new("sh").args(["-c", write]).arg(program).arg(text).status()?;
        assert!(written.success());
    }
    let config_text = format!(
        "usage_assumed_percent = 10\n[[ssh_device]]\nid = 'far'\nuser = 'someone'\naddress = 'host'\n\
         key = '/test-key'\nroot = '{}'\nprojects = []\nenv_version = '1'\nssh = '{}'\n",
        root.display(),
        ssh.display()
    );

    let socket = dir.join("s.sock");
    let journal = dir.join("j.jsonl");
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
        config_text,
        // The creation session runs here through the stand-in ssh: never a real harness.
        claude: claude.display().to_string(),
    };
    let driver = build_driver(&mut core, options)?;
    let live = pages(Some(&driver));
    let stop = Arc::new(AtomicBool::new(false));
    let (path, stopped) = (socket.clone(), stop.clone());
    let every = Duration::from_millis(20);
    let server = std::thread::spawn(move || serve_loop(core, &path, stopped, every, Some(driver), live));

    let mut other = CoreLink::new(socket.clone(), LIMIT);
    // The socket appears only once the serving thread has bound it.
    let started = Instant::now();
    let mut first = other.page(&Query::Projects);
    while matches!(first, Err(LinkError::Transport { .. })) && started.elapsed() < LIMIT {
        std::thread::sleep(Duration::from_millis(10));
        first = other.page(&Query::Projects);
    }
    assert!(first.is_ok(), "{first:?}");
    let made = root.join("new");
    let create = Action::CreateFolder {
        device: "far".into(),
        path: made.display().to_string(),
    };
    let project = |name: &str, folder: &Path| Action::CreateProject {
        project: NewProject {
            name: name.into(),
            connection: "conn-a".into(),
            device: "far".into(),
            folder: folder.display().to_string(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        },
    };
    let mut done = Vec::new();
    for action in [create, project("fresh", &made)] {
        for marker in [&asked, &release] {
            drop(std::fs::remove_file(marker));
        }
        let socket = socket.clone();
        let slow = std::thread::spawn(move || CoreLink::new(socket, LIMIT).act(&action));
        let started = Instant::now();
        while !asked.exists() && started.elapsed() < LIMIT {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(asked.exists(), "the stand-in ssh was not asked");
        let meanwhile = other.page(&Query::Projects);
        let pending = !slow.is_finished();
        std::fs::write(&release, "")?;
        done.push(slow.join().map_err(|_| "client thread panicked")?);
        assert!(meanwhile.is_ok(), "{meanwhile:?}");
        assert!(pending, "the slow action ended before the release");
    }
    let lost = other.act(&project("lost", &dir.join("unreachable-folder")));
    let created = made.is_dir();
    stop.store(true, SeqCst);
    server.join().map_err(|_| "server thread panicked")??;
    let core = Core::open(&journal)?;
    let of = |name: &str, kind: &str| {
        let events = core.events_after(0).iter().map(|r| r.event());
        events
            .filter(|e| e.project == name && e.kind == kind)
            .collect::<Vec<_>>()
    };
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(done[0], Ok(Done { seq: None }));
    assert!(created, "the folder was not created");
    assert!(matches!(done[1], Ok(Done { seq: Some(_) })), "{done:?}");
    assert_eq!(of("fresh", "session_created").len(), 1);
    assert!(of("fresh", "creation_session_failed").is_empty());
    assert!(
        matches!(&lost, Err(LinkError::Unavailable { reason }) if reason.contains("the project was created")),
        "{lost:?}"
    );
    assert_eq!(of("lost", "project_created").len(), 1);
    assert!(of("lost", "session_created").is_empty());
    let failed = of("lost", "creation_session_failed");
    assert_eq!(failed.len(), 1);
    let reason = failed[0].data.as_ref().and_then(|data| data["reason"].as_str());
    assert!(reason.is_some_and(|r| r.contains("unreachable")), "{reason:?}");
    Ok(())
}
