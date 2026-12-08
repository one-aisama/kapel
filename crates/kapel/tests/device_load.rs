//! A line is held while every measured device is loaded and starts when the ssh device reports idle (R-067, R-072).
#![cfg(target_os = "linux")]

use kapel::devbeat::Alive;
use kapel::devdesk::DeviceDesk;
use kapel::devload::{Meter, Meters};
use kapel::localdevices::connect_device;
use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_device::fit::Load;
use kapel_device::waitreason::WaitReason;
use kapel_device::{DeviceCard, DeviceId, parse_ssh_devices};
use kapel_journal::Event;
use kapel_metrics::settings::Settings;
use kapel_runs::run::RunId;
use kapel_wire::device::device_event;
use kapel_wire::runevents::record_run_queued;
use kapel_wire::settingslog::change_setting;
use std::path::PathBuf;
use std::process::Command;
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

/// A stand-in ssh: a Linux device of 8192 MiB and 4 cores whose load is what the file `load` beside it holds.
const SSH: &str = r#"#!/bin/sh
for last; do :; done
case "$last" in
*loadavg*) cat "$(dirname "$0")/load";;
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo 'claude_version=2.1.0 (Claude Code)';;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
esac
"#;

const FULL: &str = "MemTotal: 8388608 kB\nMemAvailable: 0 kB\n4.00 4.00 4.00 5/100 123\n";
const IDLE: &str = "MemTotal: 8388608 kB\nMemAvailable: 8388608 kB\n0.00 0.00 0.00 1/100 123\n";

/// Builds the temp project, the stand-in ssh and a stand-in claude that never answers, so a run keeps going.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && printf '#!/bin/sh\nwhile read -r line; do :; done\n' > "$1/claude" &&
printf '%s' "$4" > "$1/ssh" && chmod +x "$1/claude" "$1/ssh" && cd "$1/repo" &&
printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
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

/// Every device gives its sign of life.
struct Up;

impl Alive for Up {
    fn alive(&mut self, _device: &str) -> bool {
        true
    }
}

/// Keeps the local device fully loaded, whatever this machine does, and measures the others for real.
struct LocalFull(Meters);

impl Meter for LocalFull {
    fn measure(&mut self, card: &DeviceCard) -> Option<Load> {
        if card.id.as_str() != "local" {
            return self.0.measure(card);
        }
        Some(Load {
            used_memory_mib: u64::MAX,
            busy_cores: u32::MAX,
            sessions: 1,
        })
    }
}

fn of_kind<'a>(core: &'a Core, kind: &str) -> Vec<&'a Event> {
    let events = core.events_after(0).iter().map(|r| r.event());
    events.filter(|e| e.kind == kind).collect()
}

#[test]
fn a_line_is_held_while_the_measured_devices_are_loaded() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-device-load-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir.0).args([PROJECT, PLAN, SSH]);
    assert!(sh.status()?.success());
    std::fs::write(dir.0.join("load"), FULL)?;
    let config = format!(
        "usage_assumed_percent = 10\n[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\n\
         key = '{}'\nssh = '{}'\nroot = '/work'\nprojects = ['sample']\nenv_version = '0.1'\n",
        dir.0.join("test-key").display(),
        dir.0.join("ssh").display()
    );
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let mut settings = Settings::default();
    change_setting(
        &mut core,
        &mut settings,
        "sample",
        "device_load_secs",
        1,
        "owner",
        "test",
        1,
    )?;
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: dir.0.join("claude").to_string_lossy().into_owned(),
    };
    let driver = build_driver(&mut core, options)?;
    // The build only adds the local device; the desk confirms nothing, so the test stands in for the check.
    let local = DeviceId::new("local").map_err(|e| e.to_string())?;
    core.record(device_event("device_confirmed", &local, serde_json::json!({})))?;
    connect_device(&mut core, &config, "dev-a", "sample")?;
    // The desk judges only runs already in the list; one of a unit without a status is never closed as dead.
    record_run_queued(&mut core, "sample", RunId(1), "U-9")?;
    let meters = Meters {
        devices: parse_ssh_devices(&config)?.into(),
    };
    let desk = DeviceDesk::open(&mut core, "sample", Box::new(Up))?.with_meter(Box::new(LocalFull(meters)));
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

    // The same desk measures again after the interval and sees the idle ssh device.
    std::fs::write(dir.0.join("load"), IDLE)?;
    // A generous limit: a loaded machine is slow to measure and to start; a pass never waits it out.
    let deadline = Instant::now() + Duration::from_secs(180);
    while of_kind(&core, "run_started").is_empty() && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let started = of_kind(&core, "run_started");
    assert_eq!(started.len(), 1, "{started:?}, journal: {:#?}", core.events_after(0));
    assert_eq!(started[0].unit.as_deref(), Some("U-1"));
    assert_eq!(of_kind(&core, "run_waits").len(), 1);
    Ok(())
}
