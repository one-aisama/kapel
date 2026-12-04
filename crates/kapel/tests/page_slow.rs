//! A slow ssh folder query of a served core does not hold up the pages of other clients (R-125, R-142).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_link::{Folders, Link, LinkError, Page, Query};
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

#[test]
fn another_page_is_answered_while_an_ssh_folder_query_waits() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-slow-{}", std::process::id()));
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
    std::fs::create_dir_all(root.join("old"))?;
    // The stand-in ssh notes that it was asked, waits for the marker, then runs the command here.
    let (ssh, asked, marker) = (dir.join("ssh"), dir.join("asked"), dir.join("marker"));
    let script = format!(
        "#!/bin/sh\nfor last; do :; done\n: > '{}'\nwhile [ -d '{}' ] && [ ! -e '{}' ]; do sleep 0.05; done\nexec sh -c \"$last\"\n",
        asked.display(),
        dir.display(),
        marker.display()
    );
    // A child writes the program: a file this process wrote may be busy while it is forked.
    let write = "printf %s \"$1\" > \"$0\" && chmod 755 \"$0\"";
    let written = Command::new("sh").args(["-c", write]).arg(&ssh).arg(script).status()?;
    assert!(written.success());
    let config_text = format!(
        "usage_assumed_percent = 10\n[[ssh_device]]\nid = 'far'\nuser = 'someone'\naddress = 'host'\n\
         key = '/test-key'\nroot = '{}'\nprojects = []\nenv_version = '1'\nssh = '{}'\n",
        root.display(),
        ssh.display()
    );

    let socket = dir.join("s.sock");
    let mut core = Core::open(&dir.join("j.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        config_text,
        claude: "claude".into(),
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
    let slow = std::thread::spawn(move || {
        CoreLink::new(socket, LIMIT).page(&Query::Folders {
            device: "far".into(),
            path: String::new(),
        })
    });
    let started = Instant::now();
    while !asked.exists() && started.elapsed() < LIMIT {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(asked.exists(), "the stand-in ssh was not asked");
    let meanwhile = other.page(&Query::Projects);
    let pending = !slow.is_finished();
    std::fs::write(&marker, "")?;
    let folders = slow.join().map_err(|_| "client thread panicked")?;
    stop.store(true, SeqCst);
    server.join().map_err(|_| "server thread panicked")??;
    std::fs::remove_dir_all(&dir)?;
    assert!(meanwhile.is_ok(), "{meanwhile:?}");
    assert!(pending, "the folder query ended before the marker");
    let expected = Folders {
        path: root.display().to_string(),
        entries: vec!["old".into()],
    };
    assert_eq!(folders, Ok(Page::Folders(expected)));
    Ok(())
}
