//! A review finding goes through the small-edit fork in a local run with a stand-in claude program (R-051).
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
unit = [
    { id = "U-1", item = "P-1", title = "t", files = ["U-1.txt"], size = 10, check = "test -f U-1.txt", what = "w" },
    { id = "U-2", item = "P-1", title = "t", files = ["U-2.txt"], size = 10, check = "test -f U-2.txt", what = "w", deps = ["U-1"] },
]
"#;

const FINDING: &str = "give the magic number a name";

/// The role comes from the --model argument, the unit from the folder. Every task that is not the center's is kept
/// beside the script, by folder. The first review passes with one finding, the center marks it small, and the
/// executor of the edit unit never ends, so that unit stays running.
const CLAUDE: &str = r#"#!/bin/sh
model="$*"
folder="${PWD##*/}"
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    case "$model" in
        *c1*) answer='DECISION: edit\n{\"small\":true,\"title\":\"name it\",\"what\":\"give the magic number a name\",\"files\":[\"d.txt\"],\"size\":3,\"check\":\"test -f d.txt\"}' ;;
        *)
            printf '%s\n' "$line" >> "$0.task-$folder"
            case "$line" in
                *VERDICT*) answer='VERDICT: pass\nfine'
                    [ -e "$0.found" ] || answer="$answer"'\nFINDING: d.txt | 3 | give the magic number a name | test -f d.txt'
                    : > "$0.found" ;;
                *)
                    [ "$folder" != U-1-F1 ] || continue
                    echo x > "$folder.txt" && git add -A &&
                        git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
                    answer=done ;;
            esac ;;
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

/// Runs git in `repo`, which must succeed.
fn git(repo: &Path, args: &[&str]) -> R {
    let mut git = Command::new("git");
    git.arg("-C").arg(repo);
    git.args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
    let output = git.args(["-c", "commit.gpgsign=false"]).args(args).output()?;
    assert!(output.status.success(), "git {args:?}: {output:?}");
    Ok(())
}

#[test]
fn a_review_finding_becomes_its_own_running_unit() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-edit-fork-{}", std::process::id())));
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
    let status = |core: &Core, id: &str| {
        let mut units = core.units().into_iter();
        units.find(|unit| unit.id == id).and_then(|unit| unit.status)
    };
    let task = |unit: &str| std::fs::read_to_string(dir.0.join(format!("claude.task-{unit}")));
    let reached = |core: &Core| {
        status(core, "U-2") == Some(UnitStatus::Done)
            && status(core, "U-1-F1") == Some(UnitStatus::Running)
            && task("U-1-F1").is_ok()
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut turns = Vec::new();
    while !reached(&core) && Instant::now() < deadline {
        let results = format!("{:?}", driver.turn(&mut core));
        if results != "[]" {
            turns.push(results);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let kinds: Vec<_> = events.iter().map(|e| (e.kind.as_str(), &e.unit, &e.data)).collect();
    assert!(reached(&core), "journal: {kinds:#?}\nturns: {turns:#?}");

    let at = |kind: &str, unit: &str, key: &str, value: &str| {
        events.iter().position(|e| {
            let data = e.data.clone().unwrap_or_default();
            e.kind == kind && e.unit.as_deref() == Some(unit) && (key.is_empty() || data[key] == value)
        })
    };
    let order = [
        at("edit_proposed", "U-1", "what", FINDING),
        at("edit_unit_added", "U-1-F1", "what", FINDING),
        at("status", "U-1-F1", "status", "running"),
        at("session_created", "U-1-F1", "role", "executor"),
    ];
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?}: {kinds:#?}"
    );
    assert!(task("U-1-F1")?.contains(FINDING));
    // The tasks of both units of the plan, the one given out after the finding included, do not hold it.
    for entry in std::fs::read_dir(&dir.0)? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if name.starts_with("claude.task-") && !name.contains("U-1-F1") {
            let text = std::fs::read_to_string(&path)?;
            assert!(!text.contains(FINDING), "{name}: {text}");
        }
    }
    assert!(task("U-1").is_ok() && task("U-2").is_ok());
    Ok(())
}
