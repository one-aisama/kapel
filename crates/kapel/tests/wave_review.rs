//! An ended wave with an open item is reviewed by the center in a local run with a stand-in claude program (R-043).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_model::{Role, UnitStatus};
use kapel_plan::MoveProof;
use kapel_wire::status::record_move_in;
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
roles.center = { model = "c1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The center's first answer to the wave review is refused; its second one is good.
/// Each message it is asked with is kept as one line in the file `<program>.asked`.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' "$line" >> "$0.asked"
    case "$line" in
        *'not accepted'*) answer='DECISION: wave\n{\"items\":[{\"item\":\"P-1\",\"outcome\":\"continue\"}]}' ;;
        *) answer='later' ;;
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
fn an_ended_wave_with_an_open_item_is_reviewed_by_the_center() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-wave-review-{}", std::process::id())));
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
        project: repo.clone(),
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    // The only unit of the wave is dropped before the run: the wave ends and its item stays open.
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    for to in [UnitStatus::InList, UnitStatus::Dropped] {
        record_move_in(&mut core, "sample", "U-1", to, Role::Center, &proof).map_err(|e| format!("{e:?}"))?;
    }
    let mut driver = build_driver(&mut core, options)?;
    let has = |core: &Core, kind: &str| core.events_after(0).iter().any(|r| r.event().kind == kind);
    let deadline = Instant::now() + Duration::from_secs(60);
    while !has(&core, "wave_reviewed") && !has(&core, "wave_review_gave_up") && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    // A few more turns: a second review of the same wave end would show up here.
    for _ in 0..10 {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let kinds: Vec<_> = events.iter().map(|e| (e.kind.as_str(), &e.data)).collect();
    let of = |kind: &str| events.iter().find(|e| e.kind == kind);
    let end = of("wave_ended").map(|e| e.seq);
    assert!(end.is_some(), "{kinds:#?}");
    for kind in ["center_called", "wave_reviewed"] {
        assert_eq!(of(kind).and_then(|e| e.cause), end, "{kind}: {kinds:#?}");
    }
    let outcome = of("item_outcome").and_then(|e| e.data.as_ref());
    assert_eq!(outcome.map(|d| &d["item"]), Some(&"P-1".into()), "{kinds:#?}");
    assert_eq!(outcome.map(|d| &d["outcome"]), Some(&"continue".into()), "{kinds:#?}");
    let count = |kind: &str| events.iter().filter(|e| e.kind == kind).count();
    assert_eq!(count("wave_reviewed"), 1, "{kinds:#?}");
    assert_eq!(count("wave_review_gave_up"), 0, "{kinds:#?}");
    // The first answer was refused: the same stand-in was asked again, with the refusal.
    let asked = std::fs::read_to_string(dir.0.join("claude.asked"))?;
    let refused: Vec<_> = asked.lines().map(|line| line.contains("not accepted")).collect();
    assert_eq!(refused, [false, true], "{asked}");
    let called = of("center_called").and_then(|e| e.data.as_ref());
    assert_eq!(called.map(|d| &d["case"]), Some(&"wave".into()));
    Ok(())
}
