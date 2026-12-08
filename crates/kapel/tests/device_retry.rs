//! End to end: a line lost with its ssh device is retried on the other ssh device (R-063, R-064, R-115).
#![cfg(target_os = "linux")]

use kapel::devbeat::SshAlive;
use kapel::devdesk::DeviceDesk;
use kapel::devload::Meter;
use kapel::drive::Driver;
use kapel::fleet::FleetAlive;
use kapel::localdevices::connect_device;
use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_device::fit::Load;
use kapel_device::{DeviceCard, DeviceId, parse_ssh_devices};
use kapel_journal::{Event, State};
use kapel_metrics::settings::Settings;
use kapel_model::{RunOutcome, UnitStatus};
use kapel_wire::device::device_event;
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

/// A stand-in ssh that runs its command here, with the stand-in programs; unreachable while its marker `.down` exists.
const SSH: &str = r#"#!/bin/sh
[ -e "$0.down" ] && exit 255
for last; do :; done
here=${0%/*}
HOME="$here" PATH="$here:$PATH" exec sh -c "$last"
"#;

/// Builds the temp project, one ssh per device and a claude (also standing in for the sandbox programs) that
/// reads its input and never answers; in the folder of the unit it first marks that it is up. A child writes
/// the scripts, so this process never holds them open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && printf '%s' "$4" > "$1/ssh-dev-a" && cp "$1/ssh-dev-a" "$1/ssh-dev-b" &&
printf '#!/bin/sh\ncase $1 in --version) echo 2.1.0;; -V) echo socat version 1;; *) case $PWD in */U-1) : > "$0.up";; esac; while read -r l; do :; done;; esac\n' > "$1/claude" &&
chmod +x "$1/claude" "$1/ssh-dev-a" "$1/ssh-dev-b" && for p in bwrap socat cargo; do ln -s claude "$1/$p"; done &&
cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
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

/// The local device is fully loaded and every ssh device is idle.
struct LocalFull;

impl Meter for LocalFull {
    fn measure(&mut self, card: &DeviceCard) -> Option<Load> {
        let local = card.id.as_str() == "local";
        Some(Load {
            used_memory_mib: if local { u64::MAX } else { 0 },
            busy_cores: if local { u32::MAX } else { 0 },
            sessions: 0,
        })
    }
}

fn events(core: &Core) -> impl Iterator<Item = &Event> {
    core.events_after(0).iter().map(|r| r.event())
}

/// Turns the driver until `count` runs have started, at most for two minutes; gives their devices.
fn turn_until_started(core: &mut Core, driver: &mut Driver, count: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let started = events(core).filter(|e| e.kind == "run_started");
        let devices: Vec<String> = started.filter_map(|e| e.device.clone()).collect();
        if devices.len() >= count || Instant::now() >= deadline {
            return devices;
        }
        driver.turn(core);
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_line_lost_with_its_device_is_retried_on_the_other_device() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-device-retry-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir.0).args([PROJECT, PLAN, SSH]);
    assert!(sh.status()?.success());
    let root = dir.0.display();
    let table = |id: &str| {
        format!(
            "[[ssh_device]]\nid = '{id}'\nuser = 'builder'\naddress = 'host.example'\nkey = '{root}/test-key'\n\
             ssh = '{root}/ssh-{id}'\nroot = '{root}/root-{id}'\nprojects = ['sample']\nenv_version = '0.1'\n"
        )
    };
    let config = format!("usage_assumed_percent = 10\n{}{}", table("dev-a"), table("dev-b"));
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    // The fleet of the driver is made from the devices connected before it is built.
    connect_device(&mut core, &config, "dev-a", "sample")?;
    connect_device(&mut core, &config, "dev-b", "sample")?;
    // The silence limit leaves room for a probe that is slow on a loaded machine: a device that is up stays.
    let mut settings = Settings::default();
    for (name, secs) in [
        ("device_probe_secs", 1),
        ("device_silent_secs", 15),
        ("device_load_secs", 1),
    ] {
        change_setting(&mut core, &mut settings, "sample", name, secs, "owner", "test", 1)?;
    }
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: dir.0.join("claude").to_string_lossy().into_owned(),
    };
    let driver = build_driver(&mut core, options)?;
    // The build only adds the local device; the desk confirms nothing, so the test stands in for the check.
    let local = DeviceId::new("local").map_err(|e| e.to_string())?;
    core.record(device_event("device_confirmed", &local, serde_json::json!({})))?;
    let ssh = SshAlive {
        devices: parse_ssh_devices(&config)?.into(),
    };
    let desk = DeviceDesk::open(&mut core, "sample", Box::new(FleetAlive { ssh }))?;
    let mut driver = driver.with_desk(desk.with_meter(Box::new(LocalFull)));

    let first = turn_until_started(&mut core, &mut driver, 1);
    let lost = first.first().ok_or("no run started")?.clone();
    let other = if lost == "dev-a" { "dev-b" } else { "dev-a" };
    assert!(lost == "dev-a" || lost == "dev-b", "{lost}");
    // The session is prepared off the turn: the device is cut only once the claude of the unit runs.
    let deadline = Instant::now() + Duration::from_secs(120);
    while !dir.0.join("claude.up").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(dir.0.join("claude.up").exists(), "the session did not start");
    std::fs::write(dir.0.join(format!("ssh-{lost}.down")), "")?;
    let devices = turn_until_started(&mut core, &mut driver, 2);
    assert_eq!(devices, [lost.as_str(), other]);

    let kinds = ["device_vanished", "run_returned", "run_finished", "run_started"];
    let after = events(&core).skip_while(|e| e.kind != "device_vanished");
    let seen: Vec<&Event> = after.filter(|e| kinds.contains(&e.kind.as_str())).collect();
    assert_eq!(seen.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), kinds);
    assert!(seen[..3].iter().all(|e| e.device.as_ref() == Some(&lost)), "{seen:?}");
    assert_eq!(seen[2].outcome, Some(RunOutcome::NoResult));
    assert!(events(&core).all(|e| e.outcome != Some(RunOutcome::Red)));
    let stuck = serde_json::to_value(UnitStatus::Stuck)?;
    assert!(events(&core).all(|e| e.data.as_ref().and_then(|d| d.get("status")) != Some(&stuck)));
    let state = State::from_events(core.events_after(0));
    assert_eq!(state.status_in("sample", "U-1"), Some(UnitStatus::Running));
    Ok(())
}
