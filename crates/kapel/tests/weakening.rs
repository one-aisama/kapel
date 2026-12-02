//! A unit that deletes a test goes through the separate weakening review, end to end (R-054).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_model::UnitStatus;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;
type Events = Vec<(String, serde_json::Value)>;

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
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["t.rs"], size = 10, check = "test -f t.rs", what = "w" }]
"#;

const TESTS: &str = "#[test]\nfn a() {\n    assert!(true);\n}\n\n#[test]\nfn b() {\n    assert!(true);\n}\n";

/// The executor deletes test b; the separate review gets the verdict `SEPARATE`, any other review passes.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *'separate review'*) answer='VERDICT: SEPARATE\nsaid so' ;;
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *)
            printf '#[test]\nfn a() {\n    assert!(true);\n}\n' > t.rs && git add -A &&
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

/// Runs the unit until it is Done or the separate review has answered; gives the journal events, Done and whether main moved.
fn run(label: &str, verdict: &str) -> Result<(Events, bool, bool), Box<dyn std::error::Error>> {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-weakening-{}-{label}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("a.txt", "a\n"),
        ("t.rs", TESTS),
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
    sh.args(["-c", write, "sh", &CLAUDE.replace("SEPARATE", verdict)])
        .arg(&claude);
    assert!(sh.status()?.success());

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo.clone(),
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let finished = |core: &Core| {
        let reviewed = core
            .events_after(0)
            .iter()
            .any(|r| r.event().kind == "weakening_review");
        let mut units = core.units().into_iter();
        reviewed && units.any(|unit| unit.id == "U-1" && unit.status == Some(UnitStatus::Done))
            || reviewed && verdict == "fail"
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while !finished(&core) && Instant::now() < deadline {
        drop(driver.turn(&mut core));
        std::thread::sleep(Duration::from_millis(50));
    }
    // Let a failed unit show that it stays where it is.
    for _ in 0..10 {
        drop(driver.turn(&mut core));
        std::thread::sleep(Duration::from_millis(50));
    }
    let events = core.events_after(0).iter().map(|r| r.event()).collect::<Vec<_>>();
    let events = events
        .iter()
        .map(|e| (e.kind.clone(), e.data.clone().unwrap_or_default()))
        .collect();
    let done = core
        .units()
        .iter()
        .any(|unit| unit.id == "U-1" && unit.status == Some(UnitStatus::Done));
    Ok((events, done, git(&repo, &["rev-parse", "main"])? != before))
}

/// The data of every event of `kind`.
fn data_of<'a>(events: &'a [(String, serde_json::Value)], kind: &str) -> Vec<&'a serde_json::Value> {
    events.iter().filter(|(k, _)| k == kind).map(|(_, data)| data).collect()
}

#[test]
fn an_accepted_separate_review_lets_the_unit_reach_done() -> R {
    let (events, done, _) = run("pass", "pass")?;
    assert!(done, "{events:#?}");
    assert_eq!(data_of(&events, "weakening_review_started").len(), 1, "{events:#?}");
    let reviews = data_of(&events, "weakening_review");
    assert_eq!(reviews.len(), 1, "{events:#?}");
    assert_eq!(reviews[0]["accepted"], true, "{events:#?}");
    let mut numbers: Vec<_> = data_of(&events, "session_created")
        .iter()
        .map(|d| d["number"].clone())
        .collect();
    numbers.dedup();
    assert_eq!(numbers.len(), 3, "{events:#?}");
    Ok(())
}

#[test]
fn a_failed_separate_review_keeps_the_unit_out_of_done_and_main_still() -> R {
    let (events, done, moved) = run("fail", "fail")?;
    assert!(!done, "{events:#?}");
    assert!(!moved, "main moved: {events:#?}");
    let reviews = data_of(&events, "weakening_review");
    assert_eq!(reviews.len(), 1, "{events:#?}");
    assert_eq!(reviews[0]["accepted"], false, "{events:#?}");
    let checks = data_of(&events, "code_check");
    let red = checks.iter().any(|d| d["step"] == "weakened tests" && d["exit"] != 0);
    assert!(red, "{events:#?}");
    Ok(())
}
