//! A setting changed in the journal while `kapel serve` runs reaches the next turn without a restart (R-106).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_wire::settingslog::change_setting;
use std::process::Command;

type R = Result<(), Box<dyn std::error::Error>>;

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
gate = [{ name = "a", run = "test -f a.txt", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [
    { id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" },
    { id = "U-2", item = "P-1", title = "t", files = ["c.txt"], size = 10, check = "test -f c.txt", what = "w" },
]
"#;

/// A stand-in claude that answers every prompt and does no work.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"ok"}'
done
"#;

#[test]
fn a_changed_usage_limit_refuses_the_next_give_out() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-settings-live-{}", std::process::id()));
    let repo = dir.join("repo");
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
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(git)
                .args(args)
                .status()?
                .success()
        );
    }
    let claude = dir.join("claude");
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    assert!(
        Command::new("sh")
            .args(["-c", write, "sh", CLAUDE])
            .arg(&claude)
            .status()?
            .success()
    );

    let mut core = Core::open(&dir.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let first = format!("{:?}", driver.turn(&mut core));
    assert!(first.contains("Started"), "{first}");
    let mut settings = kapel_wire::settingslog::settings_from_events(core.events_after(0), "sample")?;
    change_setting(
        &mut core,
        &mut settings,
        "sample",
        "usage_stop_percent",
        5,
        "owner",
        "tighter",
        1,
    )?;
    let second = format!("{:?}", driver.turn(&mut core));
    assert!(second.contains("UsageThreshold"), "{second}");
    drop(std::fs::remove_dir_all(&dir));
    Ok(())
}
