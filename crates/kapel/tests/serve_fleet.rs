//! End to end: the desk `serve --project` opens for a fleet loses a silent device and takes it back (R-063, R-067).
#![cfg(target_os = "linux")]

use kapel::drive::Driver;
use kapel::localdevices::connect_device;
use kapel::serve::{ServeOptions, build_driver, with_local_desk};
use kapel_core::core::Core;
use kapel_device::DeviceId;
use kapel_metrics::settings::Settings;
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

/// A stand-in ssh answering like a Linux device; unreachable while its marker `.down` exists.
const SSH: &str = r#"#!/bin/sh
[ -e "$0.down" ] && exit 255
for last; do :; done
case "$last" in
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo 'claude_version=2.1.0 (Claude Code)';;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
esac
"#;

/// Builds the temp project and the stand-in ssh; a child writes the script, so this process never holds it open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && printf '%s' "$4" > "$1/ssh" && chmod +x "$1/ssh" &&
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

/// The kinds of the events of `device` from its first loss on.
fn since_the_loss(core: &Core, device: &str) -> Vec<String> {
    let events = core.events_after(0).iter().map(|r| r.event());
    let own = events.filter(|e| e.device.as_deref() == Some(device));
    let after = own.skip_while(|e| e.kind != "device_vanished");
    after.map(|e| e.kind.clone()).collect()
}

/// Turns the driver until the events of `dev-a` since its loss are `count`, at most for two minutes.
fn turn_until(core: &mut Core, driver: &mut Driver, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while since_the_loss(core, "dev-a").len() < count && Instant::now() < deadline {
        driver.turn(core);
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_desk_of_a_fleet_serve_loses_a_silent_device_and_takes_it_back() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-serve-fleet-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir.0).args([PROJECT, PLAN, SSH]);
    assert!(sh.status()?.success());
    // The usage is at its limit, so that no unit starts and only the devices move.
    let config = format!(
        "usage_assumed_percent = 100\n[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\n\
         key = '{0}/test-key'\nssh = '{0}/ssh'\nroot = '/work'\nprojects = ['sample']\nenv_version = '0.1'\n",
        dir.0.display()
    );
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    // The fleet of the driver is made from the devices connected before it is built.
    connect_device(&mut core, &config, "dev-a", "sample")?;
    // The silence limit leaves room for a probe that is slow on a loaded machine: a device that is up stays.
    let mut settings = Settings::default();
    for (name, secs) in [("device_probe_secs", 1), ("device_silent_secs", 15)] {
        change_setting(&mut core, &mut settings, "sample", name, secs, "owner", "test", 1)?;
    }
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: "claude".into(),
    };
    let driver = build_driver(&mut core, options)?;
    assert!(driver.places());
    // The build only adds the local device; the test stands in for its check.
    let local = DeviceId::new("local").map_err(|e| e.to_string())?;
    core.record(device_event("device_confirmed", &local, serde_json::json!({})))?;
    let mut driver = with_local_desk(&mut core, driver, "sample", &config)?;

    let down = dir.0.join("ssh.down");
    std::fs::write(&down, "")?;
    turn_until(&mut core, &mut driver, 1);
    assert_eq!(since_the_loss(&core, "dev-a"), ["device_vanished"]);
    std::fs::remove_file(&down)?;
    turn_until(&mut core, &mut driver, 3);
    assert_eq!(
        since_the_loss(&core, "dev-a"),
        ["device_vanished", "device_added", "device_confirmed"]
    );
    assert!(since_the_loss(&core, "local").is_empty());
    Ok(())
}
