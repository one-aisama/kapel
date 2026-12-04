//! A served executor that asks to push the main branch is denied, and its unit merges through the queue (R-077).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_model::UnitStatus;
use serde_json::Value;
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
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The reviewer is the session whose prompt names the verdict; any other session first asks to push the
/// main branch, writes the answer it gets to the file `$0.got` and then does the work.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$PWD" in */U-1) ;; *) continue ;; esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *)
            printf '%s\n' '{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"git push origin HEAD:main"}}}'
            while read -r reply; do
                case "$reply" in *'"type":"control_response"'*) break ;; esac
            done
            printf '%s\n' "$reply" >> "$0.got"
            echo b > b.txt && git add -A &&
                git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
            answer=done ;;
    esac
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
    let mut git = Command::new("git");
    git.arg("-C").arg(repo);
    git.args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
    git.args(["-c", "commit.gpgsign=false"]);
    let output = git.args(args).output()?;
    assert!(output.status.success(), "git {args:?}: {output:?}");
    Ok(String::from_utf8(output.stdout)?)
}

#[test]
fn a_served_executor_cannot_push_main() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-main-write-{}", std::process::id())));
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
    let claude = dir.0.join("claude");
    // A child writes the script: no handle of this process can keep it busy when it is run.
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
    let done = |core: &Core| {
        let mut units = core.units().into_iter();
        units.any(|unit| unit.id == "U-1" && unit.status == Some(UnitStatus::Done))
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut turns = Vec::new();
    while !done(&core) && Instant::now() < deadline {
        let results = format!("{:?}", driver.turn(&mut core));
        if results != "[]" {
            turns.push(results);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    assert!(done(&core), "journal: {events:#?}\nturns: {turns:#?}");

    let received = std::fs::read_to_string(dir.0.join("claude.got"))?;
    let reply: Value = serde_json::from_str(&received)?;
    let answer = &reply["response"]["response"];
    assert_eq!(answer["behavior"], "deny", "{received}");
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.contains("merging goes through the Kapel queue"), "{received}");

    let executor = events.iter().find_map(|e| {
        let data = e
            .data
            .as_ref()
            .filter(|data| e.kind == "session_created" && data["role"] == "executor")?;
        data["number"].as_str()
    });
    assert!(executor.is_some(), "{events:#?}");
    let triggered = events
        .iter()
        .any(|e| e.kind == "guard_trigger" && e.who.session.as_deref() == executor);
    assert!(triggered, "{events:#?}");

    assert!(events.iter().any(|e| e.kind == "merged"), "{events:#?}");
    let subjects = git(&repo, &["log", "--format=%s", "main"])?;
    assert!(subjects.lines().any(|subject| subject == "Merge U-1"), "{subjects}");
    git(&repo, &["cat-file", "-e", "main:b.txt"])?;
    Ok(())
}
