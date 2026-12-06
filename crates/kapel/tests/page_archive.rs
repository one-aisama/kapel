//! An archive over the client link ends a hosted session, and the run does not take it for a lost one (R-134).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::host::{Launching, Tag};
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_link::{Action, Link, Page, Query};
use kapel_sessions::SessionRecord;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering::SeqCst};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

/// The upper limit of every wait and timeout here, generous for a loaded machine; a wait ends on its event.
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

/// The stand-in claude: on the prompt writes its process id to the file `$0`, then reads until it is stopped.
/// It sends no init line: the archive records `session_dropped` itself for a session that sent one.
const CLAUDE: &str = r#"read -r line; echo $$ > "$0"; while read -r line; do :; done"#;

/// The record of the hosted session, number 7.
const SESSION: &str = r#"{"number": "7", "device": "local", "folder": "f", "role": "executor", "model": "m1",
    "effort": "low", "permissions": "default", "system": {"name": "sample", "package_version": "1"},
    "variant": "executor", "resumes": null}"#;

/// The temp folder, the stop flag and the serving thread; the drop ends them also after a failed assert.
struct Served(PathBuf, Arc<AtomicBool>, Option<JoinHandle<std::io::Result<()>>>);

impl Served {
    fn end(&mut self) -> R {
        self.1.store(true, SeqCst);
        let ended = self.2.take().map(|t| t.join().map_err(|_| "server thread panicked"));
        Ok(ended.transpose()?.transpose().map(drop)?)
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        // A failed test already reports its own error.
        drop((self.end(), std::fs::remove_dir_all(&self.0)));
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + LIMIT;
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_archive_over_the_socket_ends_the_session_without_losing_it() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-archive-{}", std::process::id()));
    let mut served = Served(dir.clone(), Arc::default(), None);
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    std::fs::write(repo.join(".kapel/project.toml"), PROJECT)?;
    std::fs::write(repo.join("plan.toml"), "wave = 1\n")?;
    std::fs::write(repo.join("reqs.md"), "### R-001 One\n")?;
    assert!(Command::new("git").args(["init", "-q"]).arg(&repo).status()?.success());
    let (journal, socket, pid) = (dir.join("j.jsonl"), dir.join("s.sock"), dir.join("pid"));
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
    let record: SessionRecord = serde_json::from_str(SESSION)?;
    kapel_wire::session::record_created(&mut core, &record, "sample")?;
    driver.host().ok_or("no session host")?.launch(Launching {
        folder: None,
        tag: Tag {
            record,
            unit: "U-1".into(),
        },
        program: "sh".into(),
        args: vec!["-c".into(), CLAUDE.into(), pid.to_string_lossy().into_owned()],
        hooks: Vec::new(),
        rule: Box::new(|_| None),
        prompt: "go".into(),
        pin: None,
        notes: Default::default(),
    })?;
    let live = pages(Some(&driver));
    let (path, stop, every) = (socket.clone(), served.1.clone(), Duration::from_millis(20));
    served.2 = Some(std::thread::spawn(move || {
        serve_loop(core, &path, stop, every, Some(driver), live)
    }));

    let mut id = String::new();
    wait_for("the session's process id", || {
        id = std::fs::read_to_string(&pid).unwrap_or_default();
        id.ends_with('\n')
    });
    let process = Path::new("/proc").join(id.trim());
    assert!(process.exists());
    let mut link = CoreLink::new(socket, LIMIT);
    wait_for("the server", || {
        matches!(link.page(&Query::Projects), Ok(Page::Projects(_)))
    });
    let archive = Action::ArchiveProject {
        project: "sample".into(),
    };
    let done = link.act(&archive);
    assert!(done.is_ok(), "{done:?}");
    wait_for("the end of the session's process", || !process.exists());
    // Nothing is journaled when the run takes the end as meant, so give it many turns to say otherwise.
    std::thread::sleep(Duration::from_millis(500));

    served.end()?;
    let core = Core::open(&journal)?;
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let closed = |kind: &str| {
        events
            .iter()
            .any(|e| e.kind == kind && e.who.session.as_deref() == Some("7"))
    };
    assert!(closed("session_start_rejected"));
    let lost = ["session_dropped", "executor_gave_up"];
    assert!(!events.iter().any(|e| lost.contains(&e.kind.as_str())));
    Ok(())
}
