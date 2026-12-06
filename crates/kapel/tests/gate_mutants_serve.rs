//! A served unit with a surviving mutant is red at the mutants step, seen in the journal (R-056).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use std::path::Path;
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
gate = [{ name = "a", run = "true", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }

[mutants]
coverage = "echo b.txt:1"
candidates = "echo b.txt:1:flip"
run = "true"
timeout = 60
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "true", what = "w" }]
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

/// Builds the repository and the stand-in claude in `dir`, in a child that holds no file open here.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start &&
printf '%s' "$4" > "$1/claude" && chmod +x "$1/claude"
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(std::path::PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// The journal entries of `kind` as their data.
fn data_of(core: &Core, kind: &str) -> Vec<serde_json::Value> {
    let events = core.events_after(0).iter().map(|r| r.event());
    events
        .filter(|e| e.kind == kind)
        .filter_map(|e| e.data.clone())
        .collect()
}

#[test]
fn the_served_mutants_step_is_red_with_a_surviving_mutant() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-gate-mutants-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0)?;
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir.0).args([PROJECT, PLAN, CLAUDE]);
    assert!(sh.status()?.success());
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: "usage_assumed_percent = 10".into(),
        claude: Path::new(&dir.0).join("claude").to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    while data_of(&core, "gate_tests_finished").is_empty() && Instant::now() < deadline {
        drop(driver.turn(&mut core));
        std::thread::sleep(Duration::from_millis(50));
    }
    let kinds: Vec<_> = core.events_after(0).iter().map(|r| r.event().kind.clone()).collect();
    let started = data_of(&core, "gate_test_started");
    assert_eq!(started.last().map(|d| &d["test"]), Some(&"mutants".into()), "{kinds:?}");
    let finished = data_of(&core, "gate_tests_finished");
    let want = serde_json::json!([{"name": "a", "exit": 0}, {"name": "unit check", "exit": 0}, {"name": "mutants", "exit": 1}]);
    assert_eq!(finished[0]["tests"], want, "{finished:?}");
    // The findings are journaled by the next turn at the latest.
    drop(driver.turn(&mut core));
    let found = data_of(&core, "check_findings");
    assert_eq!(found[0]["check"], "mutants", "{found:?}");
    assert_eq!(found[0]["findings"][0]["file"], "b.txt");
    Ok(())
}
