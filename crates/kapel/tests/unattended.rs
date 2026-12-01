//! A unit starts under the serving loop while no client is connected (R-010, R-091).

use kapel::drive::{Driver, Feed, serve_loop};
use kapel_core::channel::is_socket;
use kapel_core::core::Core;
use kapel_core::protocol::Response;
use kapel_core::server::request;
use kapel_metrics::settings::Settings;
use kapel_model::UnitStatus;
use kapel_plan::UsageReading;
use kapel_wire::buildloop::Signal;
use kapel_wire::giveout::GiveOutInputs;
use kapel_wire::linestart::{Executor, ExecutorStart};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;
const WAIT: Duration = Duration::from_secs(10);

const PLAN: &str = r#"
    wave = 1
    item = [{ id = "P-1", title = "t", parent = ["R-1"], wave = 1 }]
    [[unit]]
    id = "U-1"
    item = "P-1"
    title = "t"
    files = ["a.rs"]
    size = 50
    check = "cargo test"
    what = "w"
"#;

const SESSION: &str = r#"{"number": "S-1", "device": "dev-a", "folder": "f", "role": "executor",
    "model": "m1", "effort": "low", "permissions": "default",
    "system": {"name": "sys", "package_version": "1.2"}, "variant": "executor", "resumes": null}"#;

struct StandIn;

impl Executor for StandIn {
    fn start(&mut self, _unit: &str) -> Result<ExecutorStart, String> {
        Ok(ExecutorStart {
            session: serde_json::from_str(SESSION).map_err(|e| e.to_string())?,
            device: "dev-a".into(),
        })
    }
}

/// Sets the shared flag once the core shows U-1 running; sends no signals.
struct Watcher {
    running: Arc<AtomicBool>,
}

impl Feed for Watcher {
    fn reading(&mut self) -> Option<UsageReading> {
        Some(UsageReading { percent: 10 })
    }

    fn signals(&mut self, core: &Core) -> Vec<Signal> {
        let mut units = core.units().into_iter();
        if units.any(|u| u.id == "U-1" && u.status == Some(UnitStatus::Running)) {
            self.running.store(true, SeqCst);
        }
        Vec::new()
    }
}

/// The serving thread; dropping it stops the server and removes the test folder, also after a failed assert.
struct Server {
    dir: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<std::io::Result<()>>>,
}

impl Server {
    fn end(&mut self) -> R {
        self.stop.store(true, SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.join().map_err(|_| "server thread panicked")??;
        }
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // A failed test already reports its own error.
        drop(self.end());
        drop(std::fs::remove_dir_all(&self.dir));
    }
}

fn wait_for(what: &str, done: impl Fn() -> bool) -> R {
    let started = Instant::now();
    while !done() {
        if started.elapsed() > WAIT {
            return Err(format!("timed out waiting for {what}").into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// Connects a new client, reads the status of U-1 and disconnects.
fn client_sees(socket: &Path) -> Result<Option<UnitStatus>, Box<dyn std::error::Error>> {
    for line in request(socket, "{\"type\":\"state\"}", WAIT)? {
        if let Response::State { units, .. } = serde_json::from_str(&line)? {
            return Ok(units.into_iter().find(|u| u.id == "U-1").and_then(|u| u.status));
        }
    }
    Err("no state answer".into())
}

#[test]
fn a_unit_starts_with_no_client_connected() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-unattended-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let mut server = Server {
        dir: dir.clone(),
        stop: Arc::new(AtomicBool::new(false)),
        thread: None,
    };
    let socket = dir.join("s.sock");
    let running = Arc::new(AtomicBool::new(false));
    let inputs = GiveOutInputs {
        base_tip: Some("abc".into()),
        env_version_checked: true,
        known_requirements: vec!["R-1".into()],
    };
    let driver = Driver::new(
        kapel_plan::parse_plan(PLAN).map_err(|e| format!("{e:?}"))?,
        "demo".into(),
        inputs,
        Settings::default(),
        Vec::new(),
        Box::new(StandIn),
        Box::new(Watcher {
            running: running.clone(),
        }),
    );
    let core = Core::open(&dir.join("j.jsonl"))?;
    let (s, stop) = (socket.clone(), server.stop.clone());
    let every = Duration::from_millis(20);
    server.thread = Some(std::thread::spawn(move || {
        serve_loop(core, &s, stop, every, Some(driver))
    }));
    wait_for("the socket", || is_socket(&socket).unwrap_or(false))?;
    wait_for("the running unit", || running.load(SeqCst))?;
    // The first client connects only now.
    assert_eq!(client_sees(&socket)?, Some(UnitStatus::Running));
    server.end()
}
