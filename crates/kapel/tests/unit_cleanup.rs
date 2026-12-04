//! End to end: the serving driver removes the folders of merged and dropped units (R-015, R-063, R-077).
#![cfg(unix)]

use kapel::drive::Driver;
use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_device::DeviceId;
use kapel_metrics::settings::Settings;
use kapel_model::RunOutcome;
use kapel_runs::run::RunId;
use kapel_wire::device::device_event;
use kapel_wire::runevents::{record_run_finished, record_run_started};
use kapel_wire::settingslog::change_setting;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "true", what = "w" }]
"#;

/// A stand-in ssh that runs a removal here and notes it in `called`: it waits while the file `hold` is beside
/// it, and is unreachable, noting that in `failed`, while the file `down` is. Anything else finds no device.
const SSH: &str = r#"#!/bin/sh
here=${0%/*}
for last; do :; done
case "$last" in *"rm -rf"*) ;; *) exit 255;; esac
echo x >> "$here/called"
n=0; while [ -e "$here/hold" ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n+1)); done
[ -e "$here/down" ] && { echo x >> "$here/failed"; exit 255; }
exec sh -c "$last"
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// The journaled removals as (unit, device, folders), those of the core first.
fn removed(core: &Core) -> Vec<(String, String, Value)> {
    let events = core.events_after(0).iter().map(|r| r.event());
    let mut found: Vec<_> = events
        .filter(|e| e.kind == "unit_folders_removed")
        .filter_map(|e| Some((e.unit.clone()?, e.device.clone()?, e.data.clone()?["folders"].take())))
        .collect();
    found.sort_by_key(|(unit, device, _)| (device != "local", unit.clone()));
    found
}

/// Turns the driver until `done`, at most for a minute.
fn turn_until(core: &mut Core, driver: &mut Driver, done: impl Fn(&Core) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done(core) {
        assert!(Instant::now() < deadline, "not done: {:?}", removed(core));
        driver.turn(core);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Turns the driver a number of times that gives an ended removal time to be taken in.
fn turn_on(core: &mut Core, driver: &mut Driver) {
    for _ in 0..20 {
        driver.turn(core);
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// How many calls the stand-in ssh noted in `file`.
fn lines(file: &Path) -> usize {
    std::fs::read_to_string(file).map_or(0, |text| text.lines().count())
}

#[test]
fn the_folders_of_merged_and_dropped_units_go_on_the_core_at_once_and_on_a_device_when_it_answers() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-unit-cleanup-{}", std::process::id())));
    let (repo, units) = (dir.0.join("repo"), dir.0.join("units"));
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    assert!(Command::new("git").args(["init", "-q"]).arg(&repo).status()?.success());
    let device = dir.0.join("device/sample");
    for unit in ["U-1", "U-2"] {
        std::fs::create_dir_all(device.join(unit))?;
        std::fs::create_dir_all(device.join(format!("{unit}.git")))?;
        std::fs::create_dir_all(units.join(unit))?;
        std::fs::create_dir_all(units.join(format!("review-{unit}-1")))?;
        std::fs::write(units.join(format!("{unit}.base")), "abc")?;
    }
    let [ssh, hold, down, called, failed] = ["ssh", "hold", "down", "called", "failed"].map(|name| dir.0.join(name));
    // A child writes the stand-in, so that no thread of this test holds it open for writing when it is run.
    let mut write = Command::new("sh");
    write.args(["-c", r#"printf '%s' "$2" > "$1" && chmod +x "$1""#, "sh"]);
    assert!(write.arg(&ssh).arg(SSH).status()?.success());
    std::fs::write(&hold, "")?;
    std::fs::write(&down, "")?;
    // The usage is at its limit, so that no unit starts.
    let config = format!(
        "usage_assumed_percent = 100\n[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\n\
         key = '{0}/test-key'\nssh = '{0}/ssh'\nroot = '{0}/device'\nprojects = ['sample']\nenv_version = '1'\n",
        dir.0.display()
    );
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let id = DeviceId::new("dev-a").map_err(|e| e.to_string())?;
    let card = json!({"os": "linux", "os_version": "6", "memory_mib": 4096, "cores": 8,
        "cpu_model": "m", "programs": {}, "env_version": "1", "projects": ["sample"], "kind": "own"});
    core.record(device_event("device_added", &id, card))?;
    let (mut settings, retry) = (Settings::default(), "unit_folder_retry_secs");
    change_setting(&mut core, &mut settings, "sample", retry, 3, "owner", "test", 1)?;
    let options = ServeOptions {
        project: repo,
        config_text: config,
        claude: "claude".into(),
    };
    // The stand-in clock of the removals: it moves only when this test moves it.
    let clock = Arc::new(AtomicU64::new(1000));
    let seen = clock.clone();
    let mut driver = build_driver(&mut core, options)?.with_clock(move || seen.load(Ordering::SeqCst));
    for (run, unit, status) in [(1, "U-1", "merged"), (2, "U-2", "dropped")] {
        record_run_started(&mut core, "sample", RunId(run), unit, "dev-a")?;
        record_run_finished(&mut core, "sample", RunId(run), unit, Some("dev-a"), RunOutcome::Green)?;
        let event = json!({"seq": 0, "kind": "status", "project": "sample", "who": {"role": "program"},
            "unit": unit, "data": {"status": status}});
        core.record(serde_json::from_value(event)?)?;
    }
    let expected = |device: &str, unit: &str| {
        let folders = match device {
            "local" => json!([unit, format!("review-{unit}-1"), format!("{unit}.base")]),
            _ => json!([unit, format!("{unit}.git")]),
        };
        (unit.to_string(), device.to_string(), folders)
    };
    let core_done = [expected("local", "U-1"), expected("local", "U-2")];
    // Both removals on the device wait in ssh: the turns go on and the core is done without them.
    turn_until(&mut core, &mut driver, |core| {
        removed(core).len() >= 2 && lines(&called) == 2
    });
    assert_eq!(removed(&core), core_done);
    assert_eq!(lines(&failed), 0);
    // Only the file of the environment check may be left in the units folder.
    for entry in std::fs::read_dir(units)? {
        assert_eq!(entry?.file_name(), ".environment.json");
    }

    std::fs::remove_file(&hold)?;
    turn_until(&mut core, &mut driver, |_| lines(&failed) >= 2);
    // The clock stands at 1000: the failures are taken in and nothing is retried or journaled.
    turn_on(&mut core, &mut driver);
    assert_eq!((lines(&called), lines(&failed)), (2, 2));
    assert_eq!(removed(&core), core_done);
    assert_eq!(std::fs::read_dir(&device)?.count(), 4);

    std::fs::remove_file(&down)?;
    // One second before the retry time of 1003.
    clock.store(1002, Ordering::SeqCst);
    turn_on(&mut core, &mut driver);
    assert_eq!((lines(&called), lines(&failed)), (2, 2));
    assert_eq!(removed(&core), core_done);

    // Past it, also for a failure that was only taken in at 1002.
    clock.store(1006, Ordering::SeqCst);
    turn_until(&mut core, &mut driver, |core| removed(core).len() >= 4);
    turn_on(&mut core, &mut driver);
    assert_eq!((lines(&called), lines(&failed)), (4, 2));
    let device_done = [expected("dev-a", "U-1"), expected("dev-a", "U-2")];
    assert_eq!(removed(&core), [core_done, device_done].concat());
    assert_eq!(std::fs::read_dir(&device)?.count(), 0);
    Ok(())
}
