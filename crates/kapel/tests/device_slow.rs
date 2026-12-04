//! End to end: the served program keeps turning while its device desk waits for ssh devices (R-010, R-063, R-067).
#![cfg(target_os = "linux")]

use kapel::drive::Driver;
use kapel::localdevices::connect_device;
use kapel::serve::{ServeOptions, build_driver, with_local_desk};
use kapel_core::core::Core;
use kapel_device::DeviceId;
use kapel_device::fit::Load;
use kapel_metrics::settings::Settings;
use kapel_wire::device::device_event;
use kapel_wire::settingslog::change_setting;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The upper limit of a wait for an event, generous for a loaded machine; the wait ends on the event.
const LIMIT: Duration = Duration::from_secs(120);

/// The longest a turn may take: it allows a loaded machine and stays below the 30 s after which the program itself
/// gives up on a sign of life, the shortest wait for the blocked stand-in; a higher bound would not see that wait.
const TURN_BOUND: Duration = Duration::from_secs(25);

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

/// A stand-in ssh: notes each call in `.calls` beside itself, waits for the file `release`, then answers like
/// an idle Linux device. It gives up with an error after at least 600 s (counted pauses, so a slow machine only
/// makes it longer), so a turn that waits for it ends and fails. Removal of its folder ends the wait.
const SSH: &str = r#"#!/bin/sh
for last; do :; done
case "$last" in *loadavg*) echo load;; *) echo probe;; esac >> "$0.calls"
dir=${0%/*}
n=0
while [ -d "$dir" ] && [ ! -e "$dir/release" ]; do
n=$((n + 1)); [ "$n" -le 12000 ] || exit 1
sleep 0.05
done
case "$last" in
*loadavg*) printf 'MemTotal: 8388608 kB\nMemAvailable: 8388608 kB\n0.00 0.00 0.00 1/100 123\n';;
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo 'claude_version=2.1.0 (Claude Code)';;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
esac
"#;

/// Builds the temp project and a stand-in ssh per device; a child writes them, so this process never holds one open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && for name in ssh-a ssh-b; do printf '%s' "$4" > "$1/$name" && chmod +x "$1/$name"; done &&
: > "$1/release" && cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

/// A temp folder that is removed when dropped, also when an assert fails; that also ends a waiting stand-in.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// The calls the stand-in ssh of a device noted, sorted.
fn calls(dir: &Path, name: &str) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join(format!("{name}.calls"))).unwrap_or_default();
    let mut calls: Vec<String> = text.lines().map(str::to_owned).collect();
    calls.sort();
    calls
}

/// One turn of the driver, which must not wait for ssh.
fn turn(core: &mut Core, driver: &mut Driver) {
    let started = Instant::now();
    driver.turn(core);
    let took = started.elapsed();
    assert!(took < TURN_BOUND, "a turn took {took:?}");
    std::thread::sleep(Duration::from_millis(50));
}

/// The kinds of the events of `device` after the first `from` events, without the answers of the package
/// check: the stand-in holds no package, and those are covered by `fleet_package.rs`.
fn kinds(core: &Core, from: usize, device: &str) -> Vec<String> {
    let events = core.events_after(0).iter().skip(from).map(|r| r.event());
    let own = events.filter(|e| e.device.as_deref() == Some(device));
    let kinds = own.map(|e| e.kind.clone());
    kinds.filter(|kind| kind != "unit_withheld").collect()
}

#[test]
fn turns_return_while_ssh_waits_and_the_answers_are_acted_on_later() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-device-slow-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir.0).args([PROJECT, PLAN, SSH]);
    assert!(sh.status()?.success());
    let table = |id: &str, ssh: &str| {
        format!(
            "[[ssh_device]]\nid = '{id}'\nuser = 'builder'\naddress = 'host.example'\nkey = '{0}/test-key'\n\
             ssh = '{0}/{ssh}'\nroot = '/work'\nprojects = ['sample']\nenv_version = '0.1'\n",
            dir.0.display()
        )
    };
    // The usage is at its limit, so that no unit starts and only the devices move.
    let config = format!(
        "usage_assumed_percent = 100\n{}{}",
        table("dev-a", "ssh-a"),
        table("dev-b", "ssh-b")
    );
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    connect_device(&mut core, &config, "dev-a", "sample")?;
    connect_device(&mut core, &config, "dev-b", "sample")?;
    let mut settings = Settings::default();
    for name in ["device_probe_secs", "device_load_secs"] {
        change_setting(&mut core, &mut settings, "sample", name, 1, "owner", "test", 1)?;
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
    // One device stays in the pool, the other one has vanished; from here on ssh waits.
    let gone = DeviceId::new("dev-b").map_err(|e| e.to_string())?;
    core.record(device_event("device_vanished", &gone, serde_json::json!({})))?;
    let mut driver = with_local_desk(&mut core, driver, "sample", &config)?;
    let loads = driver.measured_loads().ok_or("no desk")?;
    std::fs::remove_file(dir.0.join("release"))?;
    for name in ["ssh-a.calls", "ssh-b.calls"] {
        std::fs::remove_file(dir.0.join(name))?;
    }
    let before = core.events_after(0).len();

    // Several intervals of the probe and of the measurement pass while ssh waits; a loaded machine may need
    // longer until every stand-in has noted its call.
    let expected_a = ["load", "probe", "probe", "probe"];
    let expected_b = ["probe", "probe"];
    let noted = || calls(&dir.0, "ssh-a").len() >= expected_a.len() && calls(&dir.0, "ssh-b").len() >= expected_b.len();
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(4) || (!noted() && started.elapsed() < LIMIT) {
        turn(&mut core, &mut driver);
    }
    // The device in the pool is asked for its load, a sign of life and the check of its card (R-062);
    // every device of the fleet is asked for its package (R-083).
    assert_eq!(calls(&dir.0, "ssh-a"), expected_a);
    assert_eq!(calls(&dir.0, "ssh-b"), expected_b);
    assert!(!loads.snapshot().contains_key("dev-a"));
    assert!(kinds(&core, before, "dev-a").is_empty() && kinds(&core, before, "dev-b").is_empty());

    std::fs::write(dir.0.join("release"), "")?;
    let deadline = Instant::now() + LIMIT;
    let arrived = |core: &Core| loads.snapshot().contains_key("dev-a") && kinds(core, before, "dev-b").len() >= 2;
    while !arrived(&core) && Instant::now() < deadline {
        turn(&mut core, &mut driver);
    }
    let idle = Load {
        used_memory_mib: 0,
        busy_cores: 0,
        sessions: 0,
    };
    assert_eq!(loads.snapshot().get("dev-a"), Some(&idle));
    assert_eq!(kinds(&core, before, "dev-b"), ["device_added", "device_confirmed"]);
    assert!(kinds(&core, before, "dev-a").is_empty());
    Ok(())
}
