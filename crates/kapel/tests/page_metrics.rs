//! The metrics page over the client link counts the code rules of the served project (R-105).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_env::generalrules::general_code_rules;
use kapel_link::{Link, MetricFigure, Page, Query};
use kapel_metrics::MetricId;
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
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
code_rules = ["rules.json"]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const RULES: &str = r#"[{"id": "own-1", "scope": "project_only", "text": "Never frobnicate the widgets."}]"#;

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
fn the_loaded_rules_share_counts_the_rule_of_the_served_project() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-metrics-{}", std::process::id()));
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
        ("rules.json", RULES),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    assert!(Command::new("git").args(["init", "-q"]).arg(&repo).status()?.success());
    let socket = dir.join("s.sock");
    let mut core = Core::open(&dir.join("j.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: "claude".into(),
    };
    let driver = build_driver(&mut core, options)?;
    let who = json!({"role": "executor", "session": "7"});
    let data = json!({"rules": ["own-1"]});
    let event = json!({"seq": 0, "kind": "rules_loaded", "project": "sample", "who": who, "data": data});
    core.record(serde_json::from_value(event)?)?;
    let live = pages(Some(&driver));
    let (path, stop) = (socket.clone(), served.stop.clone());
    let every = Duration::from_millis(20);
    served.thread = Some(std::thread::spawn(move || {
        serve_loop(core, &path, stop, every, Some(driver), live)
    }));

    let mut link = CoreLink::new(socket, LIMIT);
    let query = Query::ProjectMetrics {
        project: "sample".into(),
    };
    let started = Instant::now();
    let lines = loop {
        match link.page(&query) {
            Ok(Page::ProjectMetrics(lines)) => break lines,
            other if started.elapsed() > LIMIT => return Err(format!("{other:?}").into()),
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let names: Vec<_> = lines.iter().map(|line| line.name.as_str()).collect();
    assert_eq!(names, MetricId::ALL.map(MetricId::name));
    let loaded = lines.iter().find(|line| line.name == MetricId::LoadedRules.name());
    let entry = loaded.and_then(|line| line.entries.iter().find(|entry| entry.key == "7"));
    let general = general_code_rules().map_err(|e| format!("{e:?}"))?.rules().len();
    let whole = u64::try_from(general)? + 1;
    assert_eq!(
        entry.map(|entry| &entry.figure),
        Some(&MetricFigure::Share { part: 1, whole })
    );
    served.end()
}
