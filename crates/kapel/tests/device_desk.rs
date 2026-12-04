//! A run waits for a busy device and starts when it is free; a lost device returns its run (R-063, R-064, R-067, R-115).
#![cfg(target_os = "linux")]

use kapel::devbeat::Alive;
use kapel::devdesk::DeviceDesk;
use kapel::drive::Driver;
use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_device::fit::Load;
use kapel_device::waitreason::WaitReason;
use kapel_device::{DeviceId, PoolState};
use kapel_journal::{Event, State};
use kapel_metrics::settings::Settings;
use kapel_model::{RunOutcome, UnitStatus};
use kapel_runs::run::RunId;
use kapel_wire::device::device_event;
use kapel_wire::runevents::record_run_queued;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
gate = [{ name = "a", run = "true", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "true", what = "w" }]
"#;

/// Builds the temp project and its stand-in claude, which reads its input and never answers, so a run keeps going.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && printf '#!/bin/sh\nwhile read -r line; do :; done\n' > "$1/claude" &&
chmod +x "$1/claude" && cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// A stand-in sign of life that answers until the switch is turned off.
struct Switch(Arc<AtomicBool>);

impl Alive for Switch {
    fn alive(&mut self, _device: &str) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

fn project(tag: &str) -> R<Dir> {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-device-desk-{tag}-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir.0).args([PROJECT, PLAN]);
    assert!(sh.status()?.success());
    Ok(dir)
}

fn serve(core: &mut Core, dir: &Dir) -> R<Driver> {
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: "usage_assumed_percent = 10".into(),
        claude: dir.0.join("claude").to_string_lossy().into_owned(),
    };
    let driver = build_driver(core, options)?;
    // The build only adds the local device; the desk confirms nothing, so the test stands in for the check.
    let id = DeviceId::new("local").map_err(|e| e.to_string())?;
    core.record(device_event("device_confirmed", &id, serde_json::json!({})))?;
    Ok(driver)
}

fn of_kind<'a>(core: &'a Core, kind: &str) -> Vec<&'a Event> {
    let events = core.events_after(0).iter().map(|r| r.event());
    events.filter(|e| e.kind == kind).collect()
}

fn turn_until_started(core: &mut Core, driver: &mut Driver) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while of_kind(core, "run_started").is_empty() && Instant::now() < deadline {
        driver.turn(core);
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_waiting_run_holds_the_line_until_the_loaded_device_is_free() -> R {
    let dir = project("busy")?;
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let driver = serve(&mut core, &dir)?;
    // The desk judges only runs already in the list; one of a unit without a status is never closed as dead.
    record_run_queued(&mut core, "sample", RunId(1), "U-9")?;
    let mut desk = DeviceDesk::open(&mut core, "sample", Box::new(Switch(Arc::new(true.into()))))?;
    // More than the whole memory and every core of the local card, whatever this machine has.
    let full = Load {
        used_memory_mib: u64::MAX,
        busy_cores: u32::MAX,
        sessions: 1,
    };
    desk.loads.insert("local".into(), full);
    let mut driver = driver.with_desk(desk);
    for _ in 0..3 {
        driver.turn(&mut core);
    }
    let waits = of_kind(&core, "run_waits");
    assert_eq!(waits.len(), 1, "{waits:?}");
    assert_eq!(
        waits[0].data.as_ref().ok_or("no data")?["reason"],
        WaitReason::Busy.label()
    );
    // Only sub-centers, whose sessions have the role "center", start while the line is held.
    let center = |e: &&Event| e.data.as_ref().is_some_and(|d| d["role"] == "center");
    assert!(of_kind(&core, "session_created").iter().all(center) && of_kind(&core, "run_started").is_empty());

    // The load is gone: the driver is served again with a desk that measures none.
    drop(driver);
    let driver = serve(&mut core, &dir)?;
    let desk = DeviceDesk::open(&mut core, "sample", Box::new(Switch(Arc::new(true.into()))))?;
    turn_until_started(&mut core, &mut driver.with_desk(desk));
    let started = of_kind(&core, "run_started");
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(
        (started[0].unit.as_deref(), started[0].device.as_deref()),
        (Some("U-1"), Some("local"))
    );
    assert_eq!(of_kind(&core, "run_waits").len(), 1);
    Ok(())
}

#[test]
fn a_lost_device_returns_its_run_and_stays_vanished_after_a_restart() -> R {
    let dir = project("lost")?;
    let journal = dir.0.join("journal.jsonl");
    let mut core = Core::open(&journal)?;
    let mut driver = serve(&mut core, &dir)?;
    turn_until_started(&mut core, &mut driver);
    let run = of_kind(&core, "run_started")
        .first()
        .ok_or("no run")?
        .run
        .clone()
        .ok_or("no number")?;

    let answers = Arc::new(AtomicBool::new(true));
    let mut desk = DeviceDesk::open(&mut core, "sample", Box::new(Switch(answers.clone())))?;
    // The settings have no name for the device thresholds, so the defaults hold: silent after more than 120 s.
    let settings = Settings::default();
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    desk.tick(&mut core, &settings, now)?;
    answers.store(false, Ordering::Relaxed);
    desk.tick(&mut core, &settings, now + 120)?;
    assert!(of_kind(&core, "device_vanished").is_empty());
    desk.tick(&mut core, &settings, now + 121)?;
    driver.turn(&mut core);

    let vanished = of_kind(&core, "device_vanished");
    assert_eq!(vanished.len(), 1, "{vanished:?}");
    assert_eq!(vanished[0].device.as_deref(), Some("local"));
    // The journal's form of a finish with no result for a lost device.
    let returned = of_kind(&core, "run_returned");
    assert_eq!(returned.len(), 1, "{returned:?}");
    let data = returned[0].data.as_ref().ok_or("no data")?;
    assert_eq!(
        (data["run"].to_string(), data["cause"].as_str()),
        (run.clone(), Some("device_lost"))
    );
    // The feed settles the lost line in the same turn: its run is closed with no result.
    let finished = of_kind(&core, "run_finished");
    assert_eq!(finished.len(), 1, "{finished:?}");
    assert_eq!(
        (finished[0].run.as_ref(), finished[0].outcome),
        (Some(&run), Some(RunOutcome::NoResult))
    );
    let state = State::from_events(core.events_after(0));
    assert_eq!(state.status_in("sample", "U-1"), Some(UnitStatus::Running));

    drop((driver, desk, core));
    let mut core = Core::open(&journal)?;
    let mut desk = DeviceDesk::open(&mut core, "sample", Box::new(Switch(answers)))?;
    assert_eq!(
        desk.pool
            .pool
            .state(&DeviceId::new("local").map_err(|e| e.to_string())?),
        Some(PoolState::Vanished)
    );
    record_run_queued(&mut core, "sample", RunId(9), "U-1")?;
    desk.tick(&mut core, &settings, now + 1000)?;
    assert_eq!(of_kind(&core, "device_vanished").len(), 1);
    let waits = of_kind(&core, "run_waits");
    let last = waits.last().and_then(|e| e.data.as_ref()).ok_or("no wait")?;
    assert_eq!(last["reason"], WaitReason::NoDevice.label());
    Ok(())
}
