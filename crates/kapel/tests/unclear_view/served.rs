//! The sample project served on a socket, and what the live unclear view test reads over the client link (R-019).

use crate::project;
use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_link::{Link, Notification, NotificationKind, Page, Query};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The serving thread and its temp folder; both go away also after a failed assert.
pub struct Served {
    pub dir: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<std::io::Result<()>>>,
}

impl Drop for Served {
    fn drop(&mut self) {
        self.stop.store(true, SeqCst);
        // A failed test already reports its own error.
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
        drop(std::fs::remove_dir_all(&self.dir));
    }
}

/// Writes the sample project into `dir` and serves it; returns the server and a link to its socket.
pub fn serve(dir: PathBuf) -> R<(Served, CoreLink)> {
    let mut served = Served {
        dir,
        stop: Arc::new(AtomicBool::new(false)),
        thread: None,
    };
    let (repo, claude) = project::write(&served.dir)?;
    let mut core = Core::open(&served.dir.join("j.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let driver = build_driver(&mut core, options)?;
    let live = pages(Some(&driver));
    let socket = served.dir.join("s.sock");
    let (path, stop) = (socket.clone(), served.stop.clone());
    let every = Duration::from_millis(50);
    served.thread = Some(std::thread::spawn(move || {
        serve_loop(core, &path, stop, every, Some(driver), live)
    }));
    Ok((served, CoreLink::new(socket, Duration::from_secs(5))))
}

/// Waits until `done`; the error names what was last seen.
pub fn wait_for(what: &str, mut done: impl FnMut() -> Result<(), String>) -> R {
    let started = Instant::now();
    while let Err(seen) = done() {
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!("timed out waiting for {what}: {seen}").into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// The questions the notifications page lists.
pub fn questions(link: &mut CoreLink) -> Result<Vec<Notification>, String> {
    match link.page(&Query::Notifications) {
        Ok(Page::Notifications(listed)) => Ok(listed
            .into_iter()
            .filter(|n| n.kind == NotificationKind::Question)
            .collect()),
        other => Err(format!("{other:?}")),
    }
}

/// How many units of the project the state page counts under `status`.
pub fn units_in(link: &mut CoreLink, status: &str) -> Result<u32, String> {
    let query = Query::ProjectState {
        project: "sample".into(),
    };
    match link.page(&query) {
        Ok(Page::ProjectState(state)) => {
            let counted = state.units.iter().filter(|c| c.status == status);
            Ok(counted.map(|c| c.count).sum())
        }
        other => Err(format!("{other:?}")),
    }
}
