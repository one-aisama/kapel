//! End to end: a fleet device whose package check does not pass gets no line until it is repaired (R-083).
#![cfg(target_os = "linux")]

use kapel::drive::Driver;
use kapel::localdevices::connect_device;
use kapel::serve::{ServeOptions, build_driver, with_local_desk};
use kapel_core::core::Core;
use kapel_device::DeviceId;
use kapel_journal::Event;
use kapel_metrics::settings::Settings;
use kapel_project::localproject::parse_project;
use kapel_wire::device::device_event;
use kapel_wire::settingslog::change_setting;
use serde_json::json;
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

/// A stand-in ssh that reports an idle load and runs every other command here, with the stand-in programs.
const SSH: &str = r#"#!/bin/sh
for last; do :; done
case "$last" in
*loadavg*) printf 'MemTotal: 8388608 kB\nMemAvailable: 8000000 kB\n0.00 0.00 0.00 1/1 1\n'; exit 0;;
esac
here=${0%/*}
HOME="$here" PATH="$here:$PATH" exec sh -c "$last"
"#;

/// Builds the temp project, the stand-in ssh and a claude (also standing in for the sandbox programs) that
/// reads its input and never answers. A child writes the scripts, so this process never holds them open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && printf '%s' "$4" > "$1/ssh" &&
printf '#!/bin/sh\ncase $1 in --version) echo 2.1.0;; -V) echo socat version 1;; *) while read -r l; do :; done;; esac\n' > "$1/claude" &&
chmod +x "$1/claude" "$1/ssh" && for p in bwrap socat cargo; do ln -s claude "$1/$p"; done &&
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

fn events<'a>(core: &'a Core, kind: &'a str) -> impl Iterator<Item = &'a Event> {
    let all = core.events_after(0).iter().map(|r| r.event());
    all.filter(move |e| e.kind == kind)
}

/// Turns the driver until `done`, at most for a minute.
fn turn_until(core: &mut Core, driver: &mut Driver, done: impl Fn(&Core) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done(core) && Instant::now() < deadline {
        driver.turn(core);
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_device_with_a_newer_package_gets_a_line_only_after_its_repair() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-fleet-package-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir.0).args([PROJECT, PLAN, SSH]);
    assert!(sh.status()?.success());
    let config = format!(
        "usage_assumed_percent = 10\n[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\n\
         key = '{0}/test-key'\nssh = '{0}/ssh'\nroot = '{0}/root'\nprojects = ['sample']\nenv_version = '0.1'\n",
        dir.0.display()
    );
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    connect_device(&mut core, &config, "dev-a", "sample")?;
    let fleet = kapel::fleet::fleet(&config, core.events_after(0), "sample")?;
    let newer = PROJECT.replace(r#"env_version = "1""#, r#"env_version = "2""#);
    let newer = parse_project(&newer).map_err(|e| format!("{e:?}"))?;
    kapel::remoteenv::ensure(&fleet["dev-a"], &newer)?;
    let mut settings = Settings::default();
    for name in ["device_check_secs", "device_load_secs"] {
        change_setting(&mut core, &mut settings, "sample", name, 1, "owner", "test", 1)?;
    }
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: dir.0.join("claude").to_string_lossy().into_owned(),
    };
    let driver = build_driver(&mut core, options)?;
    // The local device admits every project that asks (R-060) and its load is the real one of this machine. Its card
    // has less memory than a new line needs free, so that every line needs the fleet however idle this machine is.
    let local = DeviceId::new("local").map_err(|e| e.to_string())?;
    let card = json!({"os": "linux", "os_version": "6", "memory_mib": 1, "cores": 4, "cpu_model": "m",
        "programs": {}, "env_version": "1", "projects": ["sample"], "kind": "own"});
    core.record(device_event("device_added", &local, card))?;
    core.record(device_event("device_confirmed", &local, json!({})))?;
    let mut driver = with_local_desk(&mut core, driver, "sample", &config)?;

    turn_until(&mut core, &mut driver, |core| events(core, "unit_withheld").count() > 0);
    // Long enough for the load of the device and for further package checks.
    let later = Instant::now() + Duration::from_secs(3);
    turn_until(&mut core, &mut driver, |_| Instant::now() >= later);
    let withheld: Vec<_> = events(&core, "unit_withheld")
        .map(|e| (e.device.as_deref(), e.package_version.as_deref()))
        .collect();
    assert_eq!(withheld, [(Some("dev-a"), Some("2"))]);
    assert_eq!(events(&core, "run_started").count(), 0);

    // The owner's repair, in one step: a check that still runs never sees half a repository.
    let environment = dir.0.join("root/sample/.environment.git");
    std::fs::rename(environment, dir.0.join("root/sample/.environment.old"))?;
    turn_until(&mut core, &mut driver, |core| events(core, "run_started").count() > 0);
    let devices: Vec<_> = events(&core, "run_started").map(|e| e.device.as_deref()).collect();
    assert_eq!(devices, [Some("dev-a")]);
    Ok(())
}
