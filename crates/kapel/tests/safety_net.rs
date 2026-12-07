//! A safety-net hold of an existing project gets a center session, and its test unit is given out (R-111).
#![cfg(target_os = "linux")]

use kapel::serve::{Newcomers, ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_journal::Who;
use kapel_journal::state::STATUS_KIND;
use kapel_model::Role;
use kapel_project::projectfolders::{DeviceFolder, ProjectFolders, folders_event, project_folders};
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
gate = [{ name = "a", run = "test -f a.txt", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
roles.center = { model = "c1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", what = "w", files = ["src/a.rs"], size = 10, check = "test -f a.txt" }]
"#;

/// The center answers with one test unit; an executor does nothing.
const CLAUDE: &str = r#"#!/bin/sh
model="$*"
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    answer=done
    case "$model $line" in
        *c1*'Case: safety_net'*) answer='DECISION: compose\n{\"units\":[{\"title\":\"t\",\"what\":\"w\",\"files\":[\"src/b.rs\"],\"size\":10,\"check\":\"test -f a.txt\"}]}' ;;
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

fn has(core: &Core, kind: &str, unit: &str) -> bool {
    let mut events = core.events_after(0).iter().map(|r| r.event());
    events.any(|e| e.kind == kind && e.unit.as_deref() == Some(unit))
}

fn given(core: &Core) -> bool {
    core.events_after(0).iter().map(|r| r.event()).any(|e| {
        e.kind == STATUS_KIND
            && e.unit.as_deref() == Some("net-1-1")
            && e.data.as_ref().is_some_and(|d| d["status"] == "running")
    })
}

/// Serves the project over `journal` until the safety-net unit is given out, and checks the way there.
fn serve_until_given(dir: &Path, journal: &Path) -> R {
    let mut core = Core::open(journal)?;
    let options = ServeOptions {
        project: dir.join("repo"),
        config_text: "usage_assumed_percent = 10".into(),
        claude: dir.join("claude").to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    // As `register` does for the owner: the folder of the project on this device, whose history is then read.
    if project_folders("sample", core.events_after(0)).is_none() {
        let who = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let primary = DeviceFolder {
            device: "local".into(),
            folder: dir.join("repo").to_string_lossy().into_owned(),
        };
        let folders = ProjectFolders {
            primary,
            others: Vec::new(),
        };
        core.record(folders_event("sample", who, &folders).map_err(|e| format!("{e:?}"))?)?;
    }
    let mut newcomers = Newcomers::new(&core);
    let deadline = Instant::now() + Duration::from_secs(60);
    while !given(&core) && Instant::now() < deadline {
        newcomers.tick(&mut core, std::slice::from_ref(&driver));
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let events = core.events_after(0).iter().map(|r| r.event());
    let kinds: Vec<_> = events.map(|e| (e.kind.as_str(), &e.unit, &e.data)).collect();
    assert!(given(&core), "journal: {kinds:#?}");
    assert!(has(&core, "give_out_refused", "U-1"), "{kinds:#?}");
    assert!(has(&core, "safety_net_held", "U-1"), "{kinds:#?}");
    assert!(has(&core, "center_called", "src/a.rs"), "{kinds:#?}");
    assert!(has(&core, "center_decision", "src/a.rs"), "{kinds:#?}");
    assert!(
        !kinds.iter().any(|(kind, ..)| *kind == "plan_item_rejected"),
        "{kinds:#?}"
    );
    Ok(())
}

#[test]
fn a_safety_net_hold_gets_a_center_session_and_its_test_unit_runs() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-safetynet-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    std::fs::create_dir_all(repo.join("src"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("a.txt", "a\n"),
        ("src/a.rs", "//! a\n"),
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

    let journal = dir.0.join("journal.jsonl");
    serve_until_given(&dir.0, &journal)?;

    // A core restarted after a hold whose journal holds only the refusal.
    let text = std::fs::read_to_string(&journal)?;
    let before: String = text
        .split_inclusive('\n')
        .take_while(|line| !line.contains("safety_net_held"))
        .collect();
    assert!(before.contains("waits for a safety-net test"), "{before}");
    let restarted = dir.0.join("restarted.jsonl");
    std::fs::write(&restarted, before)?;
    serve_until_given(&dir.0, &restarted)
}
