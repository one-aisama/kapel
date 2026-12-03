//! A type sign declared by the project turns the gate red through the served driver (R-052).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use serde_json::json;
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
gate = [{ name = "a", run = "test -f a.txt", timeout = 60 }]
type_signs = [{ extension = "rs", pattern = "Box<dyn Any>" }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["t.rs"], size = 10, check = "test -f t.rs", what = "w" }]
"#;

/// The executor commits a line with the declared type; every review passes.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *)
            printf 'pub fn a(_: Box<dyn Any>) {}\n' > t.rs && git add -A &&
                git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
            answer=done ;;
    esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}'
done
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Runs git in `repo`, which must succeed; gives what it printed.
fn git(repo: &Path, args: &[&str]) -> Result<String, Box<dyn std::error::Error>> {
    let identity = [
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@localhost",
        "-c",
        "commit.gpgsign=false",
    ];
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(identity)
        .args(args)
        .output()?;
    assert!(output.status.success(), "git {args:?}: {output:?}");
    Ok(String::from_utf8(output.stdout)?)
}

#[test]
fn a_declared_type_sign_turns_the_gate_red_and_keeps_main_still() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-type-signs-{}", std::process::id())));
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
    git(&repo, &["init", "-q", "-b", "main"])?;
    git(&repo, &["add", "-A"])?;
    git(&repo, &["commit", "-q", "-m", "start"])?;
    let before = git(&repo, &["rev-parse", "main"])?;
    let claude = dir.0.join("claude");
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut sh = Command::new("sh");
    sh.args(["-c", write, "sh", CLAUDE]).arg(&claude);
    assert!(sh.status()?.success());

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo.clone(),
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let type_check = |core: &Core| {
        let mut events = core.events_after(0).iter().map(|r| r.event());
        events
            .filter(|e| e.kind == "code_check")
            .find_map(|e| e.data.clone().filter(|d| d["step"] == "weakened types"))
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while type_check(&core).is_none() && Instant::now() < deadline {
        drop(driver.turn(&mut core));
        std::thread::sleep(Duration::from_millis(50));
    }
    // A few more turns, so a merge that wrongly followed the red check would show.
    for _ in 0..20 {
        drop(driver.turn(&mut core));
        std::thread::sleep(Duration::from_millis(50));
    }
    let events = core.events_after(0).iter().map(|r| r.event()).collect::<Vec<_>>();
    let expected = json!({"step": "weakened types", "exit": 1, "findings": ["t.rs:1 Box<dyn Any>"]});
    assert_eq!(type_check(&core), Some(expected), "{events:#?}");
    assert!(events.iter().all(|e| e.kind != "merged"), "{events:#?}");
    assert_eq!(git(&repo, &["rev-parse", "main"])?, before, "{events:#?}");
    Ok(())
}
