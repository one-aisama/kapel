//! A unit advances under the serving loop while no client is connected (R-010, R-091).

use kapel::drive::{Driver, Feed, serve_loop};
use kapel_core::channel::is_socket;
use kapel_core::core::Core;
use kapel_core::pages::NoPages;
use kapel_core::protocol::Response;
use kapel_core::server::request;
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::review::{ReviewerFacts, Verdict};
use kapel_gate::steps::{Gate, StepResult};
use kapel_metrics::settings::Settings;
use kapel_model::UnitStatus;
use kapel_plan::UsageReading;
use kapel_wire::buildloop::Signal;
use kapel_wire::giveout::GiveOutInputs;
use kapel_wire::linestart::{Executor, ExecutorStart};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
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

/// What the test and the feed tell each other.
#[derive(Default)]
struct Shared {
    finish_work: AtomicBool,
    running: AtomicBool,
    queued: AtomicBool,
    /// The last journal seq when the finished work was reported.
    reported_after: AtomicU64,
}

/// Reports the finished work once, when the unit runs and the test allows it.
struct Worker(Arc<Shared>, Option<Signal>);

impl Feed for Worker {
    fn reading(&mut self, _core: &mut Core) -> Option<UsageReading> {
        Some(UsageReading { percent: 10 })
    }

    fn signals(&mut self, core: &mut Core) -> Vec<Signal> {
        let status = core.units().into_iter().find(|u| u.id == "U-1").and_then(|u| u.status);
        self.0.queued.fetch_or(status == Some(UnitStatus::InMergeQueue), SeqCst);
        if status != Some(UnitStatus::Running) {
            return Vec::new();
        }
        self.0.running.store(true, SeqCst);
        if !self.0.finish_work.load(SeqCst) {
            return Vec::new();
        }
        let last = core.events_after(0).last().map_or(0, |r| r.event().seq);
        self.0.reported_after.store(last, SeqCst);
        self.1.take().into_iter().collect()
    }

    fn base_tip(&mut self) -> Option<String> {
        Some("abc".into())
    }
}

fn worked() -> Result<Signal, Box<dyn std::error::Error>> {
    let tip = Fingerprint::of("abc", "1");
    let green = StepResult {
        name: "test".into(),
        exit: Some(0),
    };
    let facts = ReviewerFacts {
        reviewer_session: "r".into(),
        executor_session: "e".into(),
        reviewer_started_at: 2,
        commit_at: 1,
        history_items: 0,
    };
    let verdict = Verdict::record(&facts, tip.clone(), true, "text").map_err(|e| format!("{e:?}"))?;
    Ok(Signal::Worked {
        unit: "U-1".into(),
        mark: GateMark::from_gate(&Gate { steps: vec![green] }, tip.clone()),
        verdict,
        tip,
    })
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
fn a_unit_advances_with_no_client_connected() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-unattended-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let mut server = Server {
        dir: dir.clone(),
        stop: Arc::new(AtomicBool::new(false)),
        thread: None,
    };
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let shared = Arc::new(Shared::default());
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
        Box::new(Worker(shared.clone(), Some(worked()?))),
    );
    let core = Core::open(&journal)?;
    let (s, stop) = (socket.clone(), server.stop.clone());
    let every = Duration::from_millis(20);
    server.thread = Some(std::thread::spawn(move || {
        serve_loop(core, &s, stop, every, Some(driver), Box::new(NoPages))
    }));
    wait_for("the socket", || is_socket(&socket).unwrap_or(false))?;
    wait_for("the running unit", || shared.running.load(SeqCst))?;
    assert_eq!(client_sees(&socket)?, Some(UnitStatus::Running));
    // The first client is gone; no client is connected until the unit has advanced.
    shared.finish_work.store(true, SeqCst);
    wait_for("the queued unit", || shared.queued.load(SeqCst))?;
    assert_eq!(client_sees(&socket)?, Some(UnitStatus::InMergeQueue));
    server.end()?;
    let core = Core::open(&journal)?;
    let later = core.events_after(shared.reported_after.load(SeqCst));
    assert!(later.iter().any(|r| r.event().kind == "run_finished"));
    let queued = serde_json::json!({"status": "in_merge_queue"});
    let mut events = later.iter().map(|r| r.event());
    assert!(events.any(|e| e.kind == "status" && e.data.as_ref() == Some(&queued)));
    Ok(())
}
