//! End to end through the serve pieces: a run waits for a loaded device and starts when it is free (R-067, R-068).
#![cfg(target_os = "linux")]

use kapel::devbeat::Alive;
use kapel::devdesk::DeviceDesk;
use kapel::drive::Driver;
use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_device::fit::Load;
use kapel_device::waitreason::WaitReason;
use kapel_journal::Event;
use kapel_runs::run::RunId;
use kapel_wire::runevents::record_run_queued;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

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
    Ok(build_driver(core, options)?)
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
    // The desk judges only runs that are already in the list.
    record_run_queued(&mut core, "sample", RunId(1), "U-1")?;
    let mut desk = DeviceDesk::open(&mut core, "sample", Box::new(Switch(Arc::new(true.into()))))?;
    // The whole memory and the only core of the local card.
    let full = Load {
        used_memory_mib: 1,
        busy_cores: 1,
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
    assert!(of_kind(&core, "session_created").is_empty() && of_kind(&core, "run_started").is_empty());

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
