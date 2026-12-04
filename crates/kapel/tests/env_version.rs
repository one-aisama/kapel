//! A device with a wrong environment package version gets no unit from `kapel serve` (R-083, R-037).
#![cfg(target_os = "linux")]

use kapel::drive::Driver;
use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_project::localproject::parse_project;
use std::path::PathBuf;
use std::process::Command;

type R = Result<(), Box<dyn std::error::Error>>;

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "2"
gate = [{ name = "a", run = "test -f a.txt", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [
    { id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" },
]
"#;

/// A stand-in claude that answers every prompt and does no work.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"ok"}'
done
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// The sample project with a built driver, whose installed package is then replaced by one of `version`.
fn replaced(case: &str, version: &str) -> Result<(Dir, Core, Driver), Box<dyn std::error::Error>> {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-env-version-{case}-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("a.txt", "a\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "start"],
    ] {
        let git = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgsign=false",
        ];
        let mut command = Command::new("git");
        assert!(command.arg("-C").arg(&repo).args(git).args(args).status()?.success());
    }
    let claude = dir.0.join("claude");
    // A child writes the script, so that no writer of it is open in this process when it is run.
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut command = Command::new("sh");
    command.args(["-c", write, "sh", CLAUDE]).arg(&claude);
    assert!(command.status()?.success());

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let driver = build_driver(&mut core, options)?;
    let units = dir.0.join("units");
    std::fs::remove_file(units.join(".environment.json"))?;
    let other = PROJECT.replace(r#"env_version = "2""#, &format!(r#"env_version = "{version}""#));
    let other = parse_project(&other).map_err(|e| format!("{e:?}"))?;
    kapel::envcheck::ensure(&units, &other)?;
    Ok((dir, core, driver))
}

/// Asserts that the journal holds exactly one `unit_withheld` event, for the installed version `found`.
fn assert_withheld_once(core: &Core, found: &str) -> R {
    let events = core.events_after(0).iter().map(|r| r.event());
    let withheld: Vec<_> = events.filter(|e| e.kind == "unit_withheld").collect();
    let [event] = withheld.as_slice() else {
        return Err(format!("{withheld:?}").into());
    };
    assert_eq!(event.package_version.as_deref(), Some(found));
    assert_eq!(event.device.as_deref(), Some("local"));
    let data = event.data.as_ref().ok_or("no data")?;
    assert_eq!(data["reason"], "package version");
    assert_eq!(data["expected"], 2);
    Ok(())
}

#[test]
fn an_older_package_withholds_the_unit_until_it_is_installed_again() -> R {
    let (_dir, mut core, mut driver) = replaced("older", "1")?;
    let first = format!("{:?}", driver.turn(&mut core));
    assert!(!first.contains("Started { unit"), "{first}");
    assert_withheld_once(&core, "1")?;
    let second = format!("{:?}", driver.turn(&mut core));
    assert!(second.contains(r#"Started { unit: "U-1""#), "{second}");
    assert_withheld_once(&core, "1")
}

#[test]
fn a_newer_package_stays_withheld_with_one_event() -> R {
    let (_dir, mut core, mut driver) = replaced("newer", "3")?;
    for _ in 0..4 {
        let turn = format!("{:?}", driver.turn(&mut core));
        assert!(!turn.contains("Started { unit"), "{turn}");
    }
    assert_withheld_once(&core, "3")
}
