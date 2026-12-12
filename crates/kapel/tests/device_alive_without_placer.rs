//! A serve whose driver places no lines still probes the ssh devices of the pool: one that answers stays, one that does not is lost (R-062, R-063, R-137).
#![cfg(target_os = "linux")]

use kapel::devdesk::DeviceDesk;
use kapel::remoteserve::desk_alive;
use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_device::DeviceId;
use kapel_metrics::settings::Settings;
use kapel_model::RunOutcome;
use kapel_model::testdir::TestDir;
use kapel_runs::run::RunId;
use kapel_wire::device::device_event;
use kapel_wire::runevents::{record_run_finished, record_run_queued, record_run_started};
use serde_json::json;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type R = Result<(), Box<dyn std::error::Error>>;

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
unit = []
"#;

/// Writes an executable script from a child, so that no writer of it is open in this process when it is run.
fn script(path: &Path, text: &str) -> R {
    let write = r#"printf '%s\n' "$1" > "$2" && chmod +x "$2""#;
    assert!(
        Command::new("sh")
            .args(["-c", write, "sh", text])
            .arg(path)
            .status()?
            .success()
    );
    Ok(())
}

/// The sample repository of the served project.
fn repo(path: &Path) -> R {
    std::fs::create_dir_all(path.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
    ] {
        std::fs::write(path.join(file), text)?;
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "start"],
    ] {
        let identity = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgsign=false",
        ];
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(path)
                .args(identity)
                .args(args)
                .status()?
                .success()
        );
    }
    Ok(())
}

/// The ssh device `id` of the config, reached by the stand-in ssh that ends with `code`.
fn device(dir: &TestDir, id: &str, code: i32) -> Result<String, Box<dyn std::error::Error>> {
    let ssh = dir.join(format!("ssh-{id}"));
    script(&ssh, &format!("#!/bin/sh\nexit {code}"))?;
    Ok(format!(
        "[[ssh_device]]\nid = '{id}'\nuser = 'builder'\naddress = '{id}.example'\nkey = '{}'\nssh = '{}'\n\
         root = '{}'\nprojects = ['sample']\nenv_version = '1'\nkind = 'own'\n",
        dir.join("key").display(),
        ssh.display(),
        dir.join("root").display()
    ))
}

fn join(core: &mut Core, id: &str) -> R {
    let device = DeviceId::new(id).map_err(|error| format!("{error:?}"))?;
    let card = json!({"os": "linux", "os_version": "1", "memory_mib": 8000, "cores": 4, "cpu_model": "m",
        "programs": {}, "env_version": "1", "projects": ["sample"], "kind": "own"});
    core.record(device_event("device_added", &device, card))?;
    core.record(device_event("device_confirmed", &device, json!({})))?;
    Ok(())
}

fn vanished(core: &Core, id: &str) -> usize {
    let events = core.events_after(0).iter().map(kapel_journal::Recorded::event);
    events
        .filter(|event| event.kind == "device_vanished" && event.device.as_deref() == Some(id))
        .count()
}

#[test]
fn a_pool_device_that_answers_stays_over_several_thresholds_and_one_that_does_not_is_lost() -> R {
    let dir = TestDir::new("alive-without-placer")?;
    repo(&dir.join("repo"))?;
    let devices = device(&dir, "dev-a", 0)? + &device(&dir, "dev-b", 255)?;
    let mut core = Core::open(&dir.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: dir.join("repo"),
        config_text: devices,
        claude: "claude".to_string(),
    };
    let driver = build_driver(&mut core, options)?;
    assert!(!driver.places());
    for id in ["dev-a", "dev-b"] {
        join(&mut core, id)?;
    }
    record_run_queued(&mut core, "sample", RunId(1), "U-1")?;
    record_run_started(&mut core, "sample", RunId(1), "U-1", "dev-a")?;
    let mut desk = DeviceDesk::open(&mut core, "sample", desk_alive(&driver))?;
    let settings = Settings::default();
    let start = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    for step in 0..60 {
        desk.tick(&mut core, &settings, start + step * 30)?;
        if step == 30 {
            record_run_finished(&mut core, "sample", RunId(1), "U-1", Some("dev-a"), RunOutcome::Green)?;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    assert_eq!(vanished(&core, "dev-a"), 0);
    assert!(vanished(&core, "dev-b") >= 1);
    Ok(())
}
