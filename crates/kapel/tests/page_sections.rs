//! The project sections over the client link name the documents and repository of the served project (R-107, R-127).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_link::{Document, Link, LinkError, Page, Query};
use serde_json::json;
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
code_map = "docs/map.md"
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

/// The page of `query`; the socket appears only once the serving thread has bound it.
fn page(link: &mut CoreLink, query: &Query) -> Result<Page, String> {
    let started = Instant::now();
    let mut answer = link.page(query);
    while matches!(answer, Err(LinkError::Transport { .. })) && started.elapsed() < LIMIT {
        std::thread::sleep(Duration::from_millis(10));
        answer = link.page(query);
    }
    answer.map_err(|error| format!("{error:?}"))
}

/// The documents of the Environment section and the repository of the Information tab of `project`.
fn sections(link: &mut CoreLink, project: &str) -> Result<(Vec<Document>, Option<String>), String> {
    let project = project.to_string();
    let environment = page(
        link,
        &Query::ProjectEnvironment {
            project: project.clone(),
        },
    )?;
    let info = page(link, &Query::ProjectInfo { project })?;
    match (environment, info) {
        (Page::ProjectEnvironment(section), Page::ProjectInfo(info)) => Ok((section.documents, info.repository)),
        other => Err(format!("{other:?}")),
    }
}

#[test]
fn only_the_served_project_has_its_documents_and_repository() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-sections-{}", std::process::id()));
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
    let socket = dir.join("s.sock");
    let mut core = Core::open(&dir.join("j.jsonl"))?;
    let options = ServeOptions {
        project: repo.clone(),
        config_text: "usage_assumed_percent = 10".into(),
        claude: "claude".into(),
    };
    let driver = build_driver(&mut core, options)?;
    let package = json!({"version": 1, "elements": [], "docs": []});
    let card = json!({"number": 2, "name": "other", "kind": "new", "package": 1});
    let data = json!({"card": card, "package": package});
    let who = json!({"role": "program"});
    let event = json!({"seq": 0, "kind": "project_registered", "project": "other", "who": who, "data": data});
    core.record(serde_json::from_value(event)?)?;
    let live = pages(Some(&driver));
    let (path, stop) = (socket.clone(), served.stop.clone());
    let every = Duration::from_millis(20);
    served.thread = Some(std::thread::spawn(move || {
        serve_loop(core, &path, stop, every, Some(driver), live)
    }));

    let mut link = CoreLink::new(socket, LIMIT);
    let listed = [
        ("plan", "plan.toml"),
        ("requirements", "reqs.md"),
        ("code map", "docs/map.md"),
    ];
    let listed = listed.map(|(name, path)| Document {
        name: name.into(),
        path: path.into(),
    });
    let folder = repo.canonicalize()?.display().to_string();
    assert_eq!(sections(&mut link, "sample")?, (listed.to_vec(), Some(folder)));
    assert_eq!(sections(&mut link, "other")?, (Vec::new(), None));
    served.end()
}
