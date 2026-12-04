//! The folder browser lists and creates folders through the real socket of a served core (R-142).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_link::{Action, Folders, Link, LinkError, Page, Query};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::thread::JoinHandle;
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

#[test]
fn the_folder_browser_lists_and_creates_folders_through_the_socket() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-folders-{}", std::process::id()));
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
    let browsed = dir.join("browsed");
    std::fs::create_dir_all(browsed.join("old"))?;
    let socket = dir.join("s.sock");
    let mut core = Core::open(&dir.join("j.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: "claude".into(),
    };
    let driver = build_driver(&mut core, options)?;
    let live = pages(Some(&driver));
    let (path, stop) = (socket.clone(), served.stop.clone());
    let every = Duration::from_millis(20);
    served.thread = Some(std::thread::spawn(move || {
        serve_loop(core, &path, stop, every, Some(driver), live)
    }));

    let mut link = CoreLink::new(socket, LIMIT);
    let query = |device: &str, path: &str| Query::Folders {
        device: device.into(),
        path: path.into(),
    };
    let create = |device: &str, path: &str| Action::CreateFolder {
        device: device.into(),
        path: path.into(),
    };
    let root = browsed.display().to_string();
    let listing = query("local", &root);
    let listed = |entries: &[&str]| {
        Page::Folders(Folders {
            path: root.clone(),
            entries: entries.iter().map(ToString::to_string).collect(),
        })
    };
    // The socket appears only once the serving thread has bound it.
    let started = Instant::now();
    let mut first = link.page(&listing);
    while matches!(first, Err(LinkError::Transport { .. })) && started.elapsed() < LIMIT {
        std::thread::sleep(Duration::from_millis(10));
        first = link.page(&listing);
    }
    assert_eq!(first, Ok(listed(&["old"])));
    let made = browsed.join("new").display().to_string();
    let done = link.act(&create("local", &made));
    assert!(done.is_ok(), "{done:?}");
    assert_eq!(link.page(&listing), Ok(listed(&["new", "old"])));

    let relative = link.page(&query("local", "browsed"));
    assert!(matches!(relative, Err(LinkError::Refused { .. })), "{relative:?}");
    let relative = link.act(&create("local", "made-relative"));
    assert!(matches!(relative, Err(LinkError::Refused { .. })), "{relative:?}");
    let unknown = link.page(&query("far", &root));
    assert!(matches!(unknown, Err(LinkError::Unavailable { .. })), "{unknown:?}");
    let other = browsed.join("far").display().to_string();
    let unknown = link.act(&create("far", &other));
    assert!(matches!(unknown, Err(LinkError::Unavailable { .. })), "{unknown:?}");
    assert_eq!(link.page(&listing), Ok(listed(&["new", "old"])));

    served.end()
}
