//! A served run never merges a unit whose executor commits a change of the plan file (R-031).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
gate = [{ name = "a", run = "test -f plan.toml", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The executor does its work and also edits the plan; a reviewer would pass it.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *)
            echo b >> b.txt && echo '# mine' >> plan.toml && git add -A &&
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
fn git(repo: &Path, args: &[&str]) -> R<String> {
    let mut git = Command::new("git");
    git.arg("-C").arg(repo);
    for setting in ["user.name=t", "user.email=t@localhost", "commit.gpgsign=false"] {
        git.args(["-c", setting]);
    }
    let output = git.args(args).output()?;
    assert!(output.status.success(), "git {args:?}: {output:?}");
    Ok(String::from_utf8(output.stdout)?)
}

#[test]
fn a_unit_whose_commit_edits_the_plan_is_not_merged() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-plan-guard-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    std::fs::write(repo.join(".kapel/project.toml"), PROJECT)?;
    std::fs::write(repo.join("plan.toml"), PLAN)?;
    std::fs::write(repo.join("reqs.md"), "### R-001 One\n- What: a thing\n")?;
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
    let deadline = Instant::now() + Duration::from_secs(60);
    // Some turns go on after the refusal: an accepted commit would be reviewed and merged in them.
    let mut turns_after = 0;
    while turns_after < 20 && Instant::now() < deadline {
        driver.turn(&mut core);
        let mut records = core.events_after(0).iter();
        turns_after += u32::from(records.any(|r| r.event().kind == "result_refused"));
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let refused = events.iter().find(|e| e.kind == "result_refused");
    let data = refused.and_then(|e| e.data.as_ref());
    let data = data.ok_or_else(|| format!("no refusal: {events:#?}"))?;
    assert_eq!(data["unit"], "U-1");
    let reason = data["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains("plan.toml") && reason.contains("restore it in a new commit"),
        "{reason}"
    );
    assert!(events.iter().all(|e| e.kind != "result_handed_in"), "{events:#?}");
    assert_eq!(git(&repo, &["show", "main:plan.toml"])?, PLAN);
    assert_eq!(git(&repo, &["ls-tree", "--name-only", "main", "b.txt"])?, "");
    Ok(())
}
