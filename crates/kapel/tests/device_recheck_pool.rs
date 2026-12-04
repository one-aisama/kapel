//! End to end: the desk of `kapel serve` checks a pooled device again and takes out one that no longer fits its card (R-062).
#![cfg(target_os = "linux")]

use kapel::devpool::DevicePool;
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

/// A stand-in ssh answering like a Linux device; its memory is what the file `memory` beside it says,
/// and each time it tells it, it adds a line to the file `asked`.
const SSH: &str = r#"#!/bin/sh
here=${0%/*}
for last; do :; done
case "$last" in
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo "memory_mib=$(cat "$here/memory")"; echo >> "$here/asked";;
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

/// The reasons of the `device_rejected` events of `dev-a`.
fn rejections(core: &Core) -> Vec<String> {
    let events = core.events_after(0).iter().map(|r| r.event());
    let rejected = events.filter(|e| e.kind == "device_rejected" && e.device.as_deref() == Some("dev-a"));
    rejected
        .filter_map(|e| Some(e.data.as_ref()?["reason"].as_str()?.to_owned()))
        .collect()
}

fn in_pool(core: &Core) -> bool {
    let pool = DevicePool::rebuild(core.events_after(0), "sample").pool;
    pool.in_pool_ids().contains(&"dev-a")
}

/// Turns the driver until `done`, at most for `limit`; the caller asserts what came.
fn turn_until(core: &mut Core, driver: &mut Driver, limit: Duration, done: impl Fn(&Core) -> bool) {
    let deadline = Instant::now() + limit;
    while !done(core) && Instant::now() < deadline {
        driver.turn(core);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The longest wait for an expected event.
const WAIT: Duration = Duration::from_secs(60);

/// A few check intervals, in which nothing more may happen.
const SETTLE: Duration = Duration::from_secs(4);

#[test]
fn a_pooled_device_that_later_reports_less_memory_is_rejected_and_leaves_the_pool() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-device-recheck-pool-{}", std::process::id())));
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
    connect_device(&mut core, &config, "dev-a", "sample")?;
    let mut settings = Settings::default();
    for name in ["device_probe_secs", "device_check_secs"] {
        change_setting(&mut core, &mut settings, "sample", name, 1, "owner", "test", 1)?;
    }
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: "claude".into(),
    };
    let driver = build_driver(&mut core, options)?;
    // The build only adds the local device; the test stands in for its check.
    let local = DeviceId::new("local").map_err(|e| e.to_string())?;
    core.record(device_event("device_confirmed", &local, serde_json::json!({})))?;
    let mut driver = with_local_desk(&mut core, driver, "sample", &config)?;

    // The connect asked once; two more answers are checks of the served desk, which the device passes.
    let asked = || std::fs::read_to_string(dir.0.join("asked")).map_or(0, |text| text.lines().count());
    turn_until(&mut core, &mut driver, WAIT, |_| asked() >= 3);
    assert!(asked() >= 3);
    assert!(rejections(&core).is_empty() && in_pool(&core));
    std::fs::write(dir.0.join("memory"), "4096\n")?;
    turn_until(&mut core, &mut driver, WAIT, |core| !rejections(core).is_empty());
    turn_until(&mut core, &mut driver, SETTLE, |_| false);
    assert_eq!(rejections(&core), ["memory_overstated"]);
    assert!(!in_pool(&core));
    Ok(())
}
