//! The sign of life of an ssh device is one cheap command over ssh (R-062, R-063).
#![cfg(target_os = "linux")]

use kapel::devbeat::{Alive, SshAlive};
use kapel::remoteclone::RemoteRepo;
use kapel::serve::{ServeOptions, build_with, with_ssh_desk};
use kapel_core::core::Core;
use kapel_device::{DeviceId, Os, parse_ssh_devices};
use kapel_wire::device::device_event;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

const SIGN: &str = "echo kapel-alive";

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

/// A plan with no unit, so the turn starts no session.
const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = []
"#;

/// A stand-in ssh that notes every command it gets and runs it here, with its own folder as home.
const COUNTED: &str = r#"#!/bin/sh
for last; do :; done
printf '%s\n' "$last" >> "$0.log"
HOME="${0%/*}" exec sh -c "$last""#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Result<Self, std::io::Error> {
        let path = std::env::temp_dir().join(format!("kapel-device-beat-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Writes an executable script from a child, so that no writer of it is open in this process when it is run.
fn script(path: &Path, text: &str) -> R {
    let write = r#"printf '%s\n' "$1" > "$2" && chmod +x "$2""#;
    let mut command = Command::new("sh");
    assert!(command.args(["-c", write, "sh", text]).arg(path).status()?.success());
    Ok(())
}

/// The local config of the ssh device `dev-a`, reached by the stand-in ssh `text` in `dir`.
fn config(dir: &Dir, text: &str) -> Result<String, Box<dyn std::error::Error>> {
    let ssh = dir.0.join("ssh");
    script(&ssh, text)?;
    Ok(format!(
        "[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\nkey = '{}'\nssh = '{}'\n\
         root = '{}'\nprojects = ['sample']\nenv_version = '1'\nkind = 'own'\n",
        dir.0.join("key").display(),
        ssh.display(),
        dir.0.join("root").display()
    ))
}

fn calls(dir: &Dir) -> String {
    std::fs::read_to_string(dir.0.join("ssh.log")).unwrap_or_default()
}

#[test]
fn each_sign_of_life_is_exactly_one_ssh_call() -> R {
    let dir = Dir::new("count")?;
    let mut alive = SshAlive {
        devices: parse_ssh_devices(&config(&dir, COUNTED)?)?,
    };
    assert!(alive.alive("dev-a"));
    assert_eq!(calls(&dir), format!("{SIGN}\n"));
    assert!(alive.job("dev-a").ok_or("no job")?());
    assert_eq!(calls(&dir), format!("{SIGN}\n{SIGN}\n"));
    Ok(())
}

#[test]
fn an_unreachable_device_is_not_alive() -> R {
    let dir = Dir::new("lost")?;
    let mut alive = SshAlive {
        devices: parse_ssh_devices(&config(&dir, "#!/bin/sh\nexit 255")?)?,
    };
    assert!(!alive.alive("dev-a"));
    assert!(!alive.job("dev-a").ok_or("no job")?());
    Ok(())
}

#[test]
fn one_beat_of_the_ssh_desk_makes_one_call_for_the_sign_of_life() -> R {
    let dir = Dir::new("desk")?;
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "start"],
    ] {
        let git = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(&repo)
            .args(git)
            .args(["-c", "commit.gpgsign=false"]);
        assert!(command.args(args).status()?.success());
    }
    let devices = config(&dir, COUNTED)?;
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let id = DeviceId::new("dev-a").map_err(|error| format!("{error:?}"))?;
    let card = json!({"os": "linux", "os_version": "1", "memory_mib": 8000, "cores": 4, "cpu_model": "m",
        "programs": {}, "env_version": "1", "projects": ["sample"], "kind": "own"});
    core.record(device_event("device_added", &id, card))?;
    core.record(device_event("device_confirmed", &id, json!({})))?;
    let device = parse_ssh_devices(&devices)?.pop().ok_or("no device")?;
    let remote = RemoteRepo {
        device,
        os: Os::Linux,
        project: "sample".into(),
    };
    let options = ServeOptions {
        project: repo,
        config_text: format!("usage_assumed_percent = 10\n{devices}"),
        claude: "claude".to_string(),
    };
    let driver = build_with(&mut core, options, None, Some(remote))?;
    let mut driver = with_ssh_desk(&mut core, driver, "sample", &devices, "dev-a")?;
    drop(driver.turn(&mut core));
    let signs = || calls(&dir).lines().filter(|line| *line == SIGN).count();
    let deadline = Instant::now() + Duration::from_secs(60);
    while signs() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    // A second call of the same beat would have followed the first at once.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(signs(), 1, "{}", calls(&dir));
    Ok(())
}
