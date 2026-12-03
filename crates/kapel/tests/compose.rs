//! An item without units is composed by the center and the composed unit is given out in a local run (R-014).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_journal::state::STATUS_KIND;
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
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }, { id = "P-2", title = "u", parent = ["R-001"], wave = 1 }]
"#;

/// The center composes P-1 when its prompt holds the parent's text and asks about P-2; an executor does nothing.
const CLAUDE: &str = r#"#!/bin/sh
model="$*"
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    answer=done
    case "$model" in
        *c1*)
            case "$line" in
                *'Plan item P-2'*) answer='DECISION: ask\n{\"question\":\"which?\",\"options\":[\"a\",\"b\"],\"recommended\":0,\"about\":\"view\"}' ;;
                *'Parent R-001'*'a thing'*) answer='DECISION: compose\n{\"units\":[{\"title\":\"t\",\"what\":\"w\",\"files\":[\"b.txt\"],\"size\":10,\"check\":\"test -f b.txt\"}]}' ;;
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

/// Runs git in `repo`, which must succeed.
fn git(repo: &Path, args: &[&str]) -> R {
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
    Ok(())
}

#[test]
fn an_item_without_units_is_composed_and_its_unit_given_out() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-compose-{}", std::process::id())));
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
    let given = |core: &Core| {
        let mut events = core.events_after(0).iter().map(|r| r.event());
        events.any(|e| {
            e.kind == STATUS_KIND
                && e.unit.as_deref() == Some("P-1-1")
                && e.data.as_ref().is_some_and(|d| d["status"] == "running")
        })
    };
    let asked = |core: &Core| {
        core.events_after(0)
            .iter()
            .any(|r| r.event().kind == "inbox_item_added")
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while !(given(&core) && asked(&core)) && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let kinds: Vec<_> = events.iter().map(|e| (e.kind.as_str(), &e.unit, &e.data)).collect();
    assert!(given(&core) && asked(&core), "journal: {kinds:#?}");

    let asks = events.iter().filter(|e| e.kind == "inbox_item_added");
    assert_eq!(asks.map(|e| e.unit.as_deref()).collect::<Vec<_>>(), [Some("P-2")]);
    assert!(
        !events
            .iter()
            .any(|e| e.kind == STATUS_KIND && e.unit.as_deref() == Some("P-2")),
        "{kinds:#?}"
    );
    // The sessions of the center desk: sub-centers have the role "center" too (R-016).
    let created = events.iter().filter(|e| e.kind == "session_created");
    let centers = created.filter(|e| e.who.session.as_ref().is_some_and(|s| s.starts_with("center-")));
    let own: Vec<bool> = centers
        .filter_map(|e| e.data.as_ref())
        .map(|d| {
            let folder = d["folder"].as_str().map(Path::new);
            folder
                .zip(d["number"].as_str())
                .is_some_and(|(folder, number)| folder.ends_with(number))
        })
        .collect();
    assert_eq!(own, [true, true], "{kinds:#?}");
    Ok(())
}
