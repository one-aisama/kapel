//! The processes page shows a journaled ssh device, which is withdrawn and reconnected through the socket (R-120, R-137).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_device::DeviceId;
use kapel_link::{Action, Link, LinkError, Machine, Page, Query};
use kapel_runs::run::RunId;
use kapel_wire::device::device_event;
use kapel_wire::runevents::{record_run_queued, record_run_started};
use serde_json::json;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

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

/// The machine of the ssh device on the processes page.
fn far(link: &mut CoreLink) -> R<Machine> {
    let page = link.page(&Query::Processes).map_err(|e| format!("{e:?}"))?;
    let Page::Processes(processes) = page else {
        return Err(format!("not the processes page: {page:?}").into());
    };
    let found = processes.machines.into_iter().find(|machine| machine.name == "far");
    Ok(found.ok_or("no machine of the device")?)
}

#[test]
fn a_device_of_the_processes_page_is_withdrawn_and_reconnected_through_the_socket() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-devices-{}", std::process::id()));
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
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: "claude".into(),
    };
    let mut driver = build_driver(&mut core, options)?;
    // The first turn does the restart recovery, which would end a run the journal holds by then.
    assert!(driver.turn(&mut core).iter().all(Result::is_ok));
    let id = DeviceId::new("far").map_err(|e| e.to_string())?;
    let card = json!({"os": "linux", "os_version": "1", "memory_mib": 4096, "cores": 8, "cpu_model": "cpu-x",
        "programs": {}, "env_version": "1", "projects": ["sample"], "kind": "own"});
    core.record(device_event("device_added", &id, card))?;
    core.record(device_event("device_confirmed", &id, json!({})))?;
    record_run_queued(&mut core, "sample", RunId(1), "U-1")?;
    record_run_started(&mut core, "sample", RunId(1), "U-1", "far")?;
    let live = pages(Some(&driver));
    let (path, stop) = (socket.clone(), served.stop.clone());
    let every = Duration::from_millis(20);
    served.thread = Some(std::thread::spawn(move || {
        serve_loop(core, &path, stop, every, Some(driver), live)
    }));

    let mut link = CoreLink::new(socket, LIMIT);
    // The socket appears only once the serving thread has bound it.
    let started = Instant::now();
    while matches!(link.page(&Query::Processes), Err(LinkError::Transport { .. })) && started.elapsed() < LIMIT {
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut shown = Machine {
        name: "far".into(),
        state: "in_pool".into(),
        busy: Some(1),
        places: Some(8),
        memory_used_mb: None,
        memory_total_mb: Some(4096),
        cpu_percent: None,
    };
    assert_eq!(far(&mut link)?, shown);

    let withdrawn = link.act(&Action::WithdrawDevice { device: "far".into() });
    assert!(withdrawn.is_ok(), "{withdrawn:?}");
    // The run that was going stays on the withdrawn device.
    shown.state = "retired".into();
    assert_eq!(far(&mut link)?, shown);

    let reconnected = link.act(&Action::ReconnectDevice { device: "far".into() });
    assert!(reconnected.is_ok(), "{reconnected:?}");
    // A device connected again must pass the check again.
    shown.state = "checking".into();
    assert_eq!(far(&mut link)?, shown);

    served.end()
}
