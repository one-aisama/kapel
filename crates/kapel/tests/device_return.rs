//! A vanished ssh device is checked again when it answers: it is back in the pool or stays out (R-062, R-063).
#![cfg(target_os = "linux")]

use kapel::devbeat::SshAlive;
use kapel::devdesk::DeviceDesk;
use kapel::devpool::DevicePool;
use kapel::drive::Driver;
use kapel::localdevices::connect_device;
use kapel::recheck::Rechecker;
use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_device::parse_ssh_devices;
use kapel_wire::settingslog::{change_setting, settings_from_events};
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

/// A stand-in ssh: unreachable while the file `down` is beside it; its memory is what the file `memory` says.
const SSH: &str = r#"#!/bin/sh
here=${0%/*}
[ -e "$here/down" ] && exit 255
for last; do :; done
case "$last" in
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo "memory_mib=$(cat "$here/memory")";;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo 'claude_version=2.1.0 (Claude Code)';;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
esac
"#;

/// Builds the temp project and the stand-in ssh; a child writes the script, so this process never holds it open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && printf '%s' "$4" > "$1/ssh" && chmod +x "$1/ssh" && echo 8192 > "$1/memory" &&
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

/// The served project with the connected device `dev-a`, probed every second and lost after 15 silent
/// seconds, far above one slow probe of the stand-in ssh on a loaded machine.
fn served(tag: &str) -> R<(Dir, Core, Driver)> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let name = format!("kapel-device-return-{tag}-{}-{stamp}", std::process::id());
    let dir = Dir(std::env::temp_dir().join(name));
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
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: "claude".into(),
    };
    let driver = build_driver(&mut core, options)?;
    connect_device(&mut core, &config, "dev-a", "sample")?;
    let mut settings = settings_from_events(core.events_after(0), "sample")?;
    for (name, secs) in [("device_probe_secs", 1), ("device_silent_secs", 15)] {
        change_setting(&mut core, &mut settings, "sample", name, secs, "owner", "test", 1)?;
    }
    let devices = parse_ssh_devices(&config)?;
    let alive = SshAlive {
        devices: devices.clone().into(),
    };
    let check = Rechecker {
        devices: devices.into(),
        claude: "claude".into(),
        project: "sample".into(),
        config,
    };
    let desk = DeviceDesk::open(&mut core, "sample", Box::new(alive))?.with_recheck(Box::new(check));
    Ok((dir, core, driver.with_desk(desk)))
}

/// The kinds of the events of `dev-a` from its first loss on.
fn since_the_loss(core: &Core) -> Vec<String> {
    let events = core.events_after(0).iter().map(|r| r.event());
    let own = events.filter(|e| e.device.as_deref() == Some("dev-a"));
    let after = own.skip_while(|e| e.kind != "device_vanished");
    after.map(|e| e.kind.clone()).collect()
}

fn in_pool(core: &Core) -> bool {
    let pool = DevicePool::rebuild(core.events_after(0), "sample").pool;
    pool.in_pool_ids().contains(&"dev-a")
}

/// Turns the driver until the events since the loss are `count`, at most for `limit`; the caller asserts what came.
fn turn_until(core: &mut Core, driver: &mut Driver, count: usize, limit: Duration) {
    let deadline = Instant::now() + limit;
    while since_the_loss(core).len() < count && Instant::now() < deadline {
        driver.turn(core);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The longest wait for an expected event.
const WAIT: Duration = Duration::from_secs(120);

/// A few probe intervals, in which nothing more may happen.
const SETTLE: Duration = Duration::from_secs(4);

#[test]
fn a_vanished_device_that_answers_again_is_checked_and_back_in_the_pool() -> R {
    let (dir, mut core, mut driver) = served("back")?;
    assert!(in_pool(&core));
    std::fs::write(dir.0.join("down"), "")?;
    turn_until(&mut core, &mut driver, 1, WAIT);
    assert!(!in_pool(&core));
    std::fs::remove_file(dir.0.join("down"))?;
    turn_until(&mut core, &mut driver, 3, WAIT);
    turn_until(&mut core, &mut driver, usize::MAX, SETTLE);
    assert_eq!(
        since_the_loss(&core),
        ["device_vanished", "device_added", "device_confirmed"]
    );
    assert!(in_pool(&core));
    Ok(())
}

#[test]
fn a_vanished_device_that_reports_less_memory_is_rejected_once_and_stays_out() -> R {
    let (dir, mut core, mut driver) = served("less")?;
    std::fs::write(dir.0.join("down"), "")?;
    turn_until(&mut core, &mut driver, 1, WAIT);
    std::fs::write(dir.0.join("memory"), "4096\n")?;
    std::fs::remove_file(dir.0.join("down"))?;
    turn_until(&mut core, &mut driver, 2, WAIT);
    turn_until(&mut core, &mut driver, usize::MAX, SETTLE);
    assert_eq!(since_the_loss(&core), ["device_vanished", "device_rejected"]);
    let mut events = core.events_after(0).iter().map(|r| r.event());
    let rejected = events
        .find(|e| e.kind == "device_rejected")
        .and_then(|e| e.data.as_ref());
    assert_eq!(rejected.ok_or("no reason")?["reason"], "memory_overstated");
    assert!(!in_pool(&core));
    Ok(())
}
