//! A stuck unit is answered by the center and goes on to Done in a local run with a stand-in claude program (R-091, R-119).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_model::UnitStatus;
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
roles.center = { model = "c1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The role comes from the --model argument; the first executor session ends without a commit,
/// the sub-center of the item escalates the stuck unit, the center says rework with a note, and the second
/// executor session sees the note and commits.
const CLAUDE: &str = r#"#!/bin/sh
model="$*"
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in *'You are a sub-center'*) sub=1 ;; esac
    case "$model" in
        *c1*) answer='DECISION: rework\n{\"note\": \"commit the work\"}'
            [ -z "$sub" ] || answer='left to the center' ;;
        *)
            case "$line" in
                *VERDICT*) answer='VERDICT: pass\nfine' ;;
                *'## From the center'*commit\ the\ work*)
                    echo b > b.txt && git add -A &&
                        git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
                    answer=done ;;
                *) answer='nothing yet' ;;
            esac ;;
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
    git.args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@localhost",
        "-c",
        "commit.gpgsign=false",
    ]);
    let output = git.args(args).output()?;
    assert!(output.status.success(), "git {args:?}: {output:?}");
    Ok(String::from_utf8(output.stdout)?)
}

#[test]
fn a_stuck_unit_is_answered_by_the_center() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-local-center-{}", std::process::id())));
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
    let kinds: Vec<_> = events.iter().map(|e| (e.kind.as_str(), &e.data)).collect();
    assert!(done(&core), "journal: {kinds:#?}\nturns: {turns:#?}");

    let at = |kind: &str, role: Option<&str>| {
        events.iter().position(|e| {
            let data = e.data.clone().unwrap_or_default();
            e.kind == kind && role.is_none_or(|role| data["role"] == role)
        })
    };
    let order = [
        at("session_created", Some("center")),
        at("center_called", None),
        at("center_decision", None),
        at("stuck_analysis", None),
        events
            .iter()
            .rposition(|e| e.kind == "status" && e.data.as_ref().is_some_and(|d| d["status"] == "done")),
    ];
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?}: {kinds:#?}"
    );
    let decision = events.iter().find(|e| e.kind == "center_decision");
    assert_eq!(
        decision.and_then(|e| e.data.as_ref()).map(|d| &d["outcome"]),
        Some(&"rework".into())
    );
    // The sessions of the center desk: sub-centers have the role "center" too (R-016).
    let centers = events.iter().filter(|e| e.kind == "session_created");
    let called = centers.filter(|e| e.who.session.as_ref().is_some_and(|s| s.starts_with("center-")));
    // One for the stuck unit, one for the review of the wave that ended while the unit was stuck (R-043).
    assert_eq!(called.count(), 2);
    Ok(())
}
