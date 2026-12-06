//! A killed local run resumes: the executor is given out, the review restarted and a held merge retried (R-010, R-099).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_model::UnitStatus;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

/// The longest wait for a state of the journal: generous, as a loaded machine is slow; a pass never waits it out.
const WAIT: Duration = Duration::from_secs(180);

/// The gate gives no result (a step over its limit) until `ok.txt` is on main; the merge folder is the only
/// one that its sandbox shares, so a marker file cannot hold it. The step limit is far above what a green
/// step needs on a loaded machine; only the held merge, which sleeps much longer, runs into it.
const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
gate = [{ name = "a", run = "case $PWD in */merge-*) test -f ok.txt || sleep 600;; esac; test -f a.txt", timeout = 15 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// Executor and reviewer sessions that find their marker missing touch it and never end their turn.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *VERDICT*) test -f REVIEW || { touch REVIEW; exec sleep 600; }; answer='VERDICT: pass\nfine' ;;
        *)
            test -f EXEC || { touch EXEC; exec sleep 600; }
            echo b > b.txt && git add -A &&
                { git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || true; }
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
    let identity = "-c user.name=t -c user.email=t@localhost -c commit.gpgsign=false";
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(identity.split(' '))
        .args(args)
        .output()?;
    assert!(output.status.success(), "git {args:?}: {output:?}");
    Ok(String::from_utf8(output.stdout)?)
}

/// Gives out U-1, drives it until `restart_at` (an event kind, a session role and the marker that its stand-in
/// touched) is seen, drops the driver and the core, and drives a new pair on the same journal to Done.
/// `markers` are the stand-in markers already set, so that those stand-ins work at once. A held merge is let go by `ok.txt`.
fn killed_run(name: &str, markers: &[&str], restart_at: (&str, &str, &str), executors: usize) -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-restart-{name}-{}", std::process::id())));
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
    let held = restart_at.0 == "merge_blocked";
    if !held {
        std::fs::write(repo.join("ok.txt"), "")?;
    }
    git(&repo, &["init", "-q", "-b", "main"])?;
    git(&repo, &["add", "-A"])?;
    git(&repo, &["commit", "-q", "-m", "start"])?;
    for marker in markers {
        std::fs::write(dir.0.join(marker), "")?;
    }
    let claude = dir.0.join("claude");
    let script = CLAUDE.replace("EXEC", &dir.0.join("EXEC").to_string_lossy());
    let script = script.replace("REVIEW", &dir.0.join("REVIEW").to_string_lossy());
    // A child writes the script: no handle of this process can keep it busy when it is run.
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut sh = Command::new("sh");
    sh.args(["-c", write, "sh", &script]).arg(&claude);
    assert!(sh.status()?.success());

    let options = || ServeOptions {
        project: repo.clone(),
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let journal = dir.0.join("journal.jsonl");
    let seen = |core: &Core, kind: &str, role: &str| {
        (core.events_after(0).iter().map(|r| r.event()))
            .any(|e| e.kind == kind && e.data.as_ref().is_none_or(|d| role.is_empty() || d["role"] == role))
    };
    let (kind, role, marker) = restart_at;
    let mut core = Core::open(&journal)?;
    let mut driver = build_driver(&mut core, options())?;
    let deadline = Instant::now() + WAIT;
    let reached = |core: &Core| seen(core, kind, role) && dir.0.join(marker).exists();
    while !reached(&core) && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let events = core.events_after(0);
    assert!(reached(&core), "no {kind} {role} before the restart: {events:#?}");
    // The host kills its sessions when the driver is dropped.
    drop((driver, core));
    if held {
        std::fs::write(repo.join("ok.txt"), "")?;
        git(&repo, &["add", "ok.txt"])?;
        git(&repo, &["commit", "-q", "-m", "ok"])?;
    }

    let mut core = Core::open(&journal)?;
    let mut driver = build_driver(&mut core, options())?;
    let done = |core: &Core| {
        let mut units = core.units().into_iter();
        units.any(|unit| unit.id == "U-1" && unit.status == Some(UnitStatus::Done))
    };
    let deadline = Instant::now() + WAIT;
    while !done(&core) && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let kinds: Vec<_> = core.events_after(0).iter().map(|r| r.event().kind.clone()).collect();
    assert!(done(&core), "journal: {kinds:#?}");
    let count = |kind: &str| kinds.iter().filter(|k| *k == kind).count();
    let sessions = (core.events_after(0).iter().map(|r| r.event()))
        .filter(|e| e.kind == "session_created" && e.data.as_ref().is_some_and(|d| d["role"] == "executor"));
    assert_eq!(sessions.count(), executors, "{kinds:#?}");
    // A sub-center is dropped by any restart, so only the orphaned unit tells that a worker was lost.
    assert_eq!(count("unit_orphaned") > 0, executors > 1, "{kinds:#?}");
    assert_eq!(count("merged"), 1, "{kinds:#?}");
    let subjects = git(&repo, &["log", "--format=%s", "main"])?;
    assert_eq!(subjects.lines().filter(|s| *s == "Merge U-1").count(), 1, "{subjects}");
    Ok(())
}

#[test]
fn a_killed_executor_is_given_out_again() -> R {
    killed_run("exec", &["REVIEW"], ("session_created", "executor", "EXEC"), 2)
}

#[test]
fn a_killed_review_gets_a_new_reviewer_and_no_new_executor() -> R {
    killed_run("review", &["EXEC"], ("session_created", "reviewer", "REVIEW"), 1)
}

#[test]
fn a_held_merge_is_retried_by_the_restarted_core() -> R {
    killed_run("merge", &["EXEC", "REVIEW"], ("merge_blocked", "", "."), 1)
}
