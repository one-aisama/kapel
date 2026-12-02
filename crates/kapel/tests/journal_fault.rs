//! A faulted journal stops the turn and the gate works again after recovery, with a stand-in claude program (R-118).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_model::UnitStatus;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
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

/// The reviewer is the session whose prompt names the verdict; any other prompt gets the work done.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *)
            echo b > b.txt && git add -A &&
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
    let mut git = Command::new("git");
    git.arg("-C").arg(repo);
    git.args("-c user.name=t -c user.email=t@localhost -c commit.gpgsign=false".split(' '));
    let output = git.args(args).output()?;
    assert!(output.status.success(), "git {args:?}: {output:?}");
    Ok(String::from_utf8(output.stdout)?)
}

/// Turns the driver until `until` holds or the deadline passes.
fn turn_until(driver: &mut kapel::drive::Driver, core: &mut Core, until: impl Fn(&Core) -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !until(core) && Instant::now() < deadline {
        driver.turn(core);
        std::thread::sleep(Duration::from_millis(50));
    }
    until(core)
}

#[test]
fn a_faulted_journal_stops_the_turn_and_the_gate_works_after_recovery() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-journal-fault-{}", std::process::id())));
    let repo = dir.0.join("repo");
    fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("a.txt", "a\n"),
    ] {
        fs::write(repo.join(file), text)?;
    }
    git(&repo, &["init", "-q", "-b", "main"])?;
    git(&repo, &["add", "-A"])?;
    git(&repo, &["commit", "-q", "-m", "start"])?;
    let claude = dir.0.join("claude");
    fs::write(&claude, CLAUDE)?;
    fs::set_permissions(&claude, Permissions::from_mode(0o755))?;

    let journal = dir.0.join("journal.jsonl");
    let mut core = Core::open(&journal)?;
    let options = ServeOptions {
        project: repo.clone(),
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let status = |core: &Core| core.units().into_iter().find(|u| u.id == "U-1").and_then(|u| u.status);
    assert!(turn_until(&mut driver, &mut core, |c| status(c) == Some(UnitStatus::InMergeQueue)));

    fs::set_permissions(&journal, Permissions::from_mode(0o400))?;
    if fs::OpenOptions::new().append(true).open(&journal).is_ok() {
        eprintln!("skipped: the journal can be written although it is read-only (root?)");
        return Ok(());
    }
    core.fail_journal_for_tests("disk full");
    let main = git(&repo, &["rev-parse", "main"])?;
    // Long enough for an unfaulted merge with the stand-in to finish.
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        assert!(driver.turn(&mut core).is_empty());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(git(&repo, &["rev-parse", "main"])?, main);
    assert_eq!(status(&core), Some(UnitStatus::InMergeQueue));

    fs::set_permissions(&journal, Permissions::from_mode(0o600))?;
    assert!(turn_until(&mut driver, &mut core, |c| status(c) == Some(UnitStatus::Done)));
    let kinds: Vec<_> = core.events_after(0).iter().map(|r| r.event().kind.as_str()).collect();
    assert!(
        kinds.contains(&"journal_recovered") && kinds.contains(&"merge_refused"),
        "{kinds:?}"
    );
    Ok(())
}
