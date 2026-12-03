//! The served loop rejects a plan item without a parent and never gives out its unit (R-032).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use std::path::{Path, PathBuf};
use std::process::Command;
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
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }, { id = "P-2", title = "t", wave = 1 }]
unit = [
  { id = "U-2", item = "P-2", title = "t", files = ["c.txt"], size = 10, check = "test -f c.txt", what = "w" },
  { id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" },
]
"#;

/// Answers every prompt and changes nothing.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}'
done
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Runs git in `repo`, which must succeed.
fn git(repo: &Path, args: &[&str]) -> R {
    let mut git = Command::new("git");
    git.arg("-C").arg(repo);
    git.args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
    git.args(["-c", "commit.gpgsign=false"]);
    let output = git.args(args).output()?;
    assert!(output.status.success(), "git {args:?}: {output:?}");
    Ok(())
}

#[test]
fn an_item_without_a_parent_is_rejected_and_its_unit_is_not_given_out() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-plan-intake-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    git(&repo, &["init", "-q", "-b", "main"])?;
    git(&repo, &["add", "-A"])?;
    git(&repo, &["commit", "-q", "-m", "start"])?;
    let claude = dir.0.join("claude");
    // A child writes the script: no handle of this process can keep it busy when it is run.
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut sh = Command::new("sh");
    sh.args(["-c", write, "sh", CLAUDE]).arg(&claude);
    assert!(sh.status()?.success());

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let started = |core: &Core, unit: &str| {
        let mut events = core.events_after(0).iter().map(|r| r.event());
        events.any(|e| e.kind == "run_started" && e.unit.as_deref() == Some(unit))
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut turns = Vec::new();
    while !started(&core, "U-1") && Instant::now() < deadline {
        turns.push(format!("{:?}", driver.turn(&mut core)));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(started(&core, "U-1"), "turns: {turns:#?}");
    // Further turns ask for the next unit again.
    for _ in 0..10 {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let rejected: Vec<_> = events.iter().filter(|e| e.kind == "plan_item_rejected").collect();
    assert_eq!(rejected.len(), 1, "{rejected:?}");
    let data = rejected[0].data.clone().unwrap_or_default();
    assert_eq!(data["item"], "P-2");
    assert_eq!(data["reason"], "P-2: item has no parent");
    let given = ["run_queued", "run_refused", "session_created", "run_started"];
    let other = events
        .iter()
        .filter(|e| e.unit.as_deref() == Some("U-2") && given.contains(&e.kind.as_str()));
    assert_eq!(other.count(), 0, "{events:#?}");
    Ok(())
}
