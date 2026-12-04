//! A red after-edit step of the fast checks goes back to the executor before any review (R-050, R-052, R-053).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

/// The after-edit step is red until `b.txt` is fixed. The select command prints nothing; the
/// selected command would be red.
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

[fast]
after_edit = [{ name = "lint", run = "grep -q fixed b.txt || { echo lint-$((40+2)); exit 3; }", timeout = 60 }]
select = { name = "select", run = "true", timeout = 60 }
selected = { name = "selected", run = "exit 9", timeout = 60 }
wider = { name = "wider", run = "true", timeout = 60 }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The executor writes a broken `b.txt`. It fixes it only in the same process, on a message that
/// carries the output of the red step.
const CLAUDE: &str = r#"#!/bin/sh
commit() { git add -A && git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work; }
worked=
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *lint-42*)
            [ "$worked" ] && echo fixed > b.txt && commit || exit 1
            answer=fixed ;;
        *)
            echo broken > b.txt && commit || exit 1
            worked=1 answer=done ;;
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

#[test]
fn a_red_after_edit_step_is_fixed_in_the_same_session_before_the_review() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-fast-checks-{}", std::process::id())));
    let repo = dir.0.join("repo");
    let claude = dir.0.join("claude");
    // A child writes the files: no handle of this process can keep the script busy when it is run.
    let setup = r#"mkdir -p "$1/.kapel" && printf '%s' "$3" > "$1/.kapel/project.toml" &&
printf '%s' "$4" > "$1/plan.toml" && printf '%s' "$5" > "$2" && chmod +x "$2" && cd "$1" &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start"#;
    let mut sh = Command::new("sh");
    sh.args(["-c", setup, "sh"]).arg(&repo).arg(&claude);
    assert!(sh.args([PROJECT, PLAN, CLAUDE]).status()?.success());

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let reviewed = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == "review_verdict");
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut turns = Vec::new();
    while !reviewed(&core) && Instant::now() < deadline {
        let results = format!("{:?}", driver.turn(&mut core));
        if results != "[]" {
            turns.push(results);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let kinds: Vec<_> = events.iter().map(|e| (e.kind.as_str(), &e.data)).collect();
    assert!(reviewed(&core), "journal: {kinds:#?}\nturns: {turns:#?}");

    // The steps of the attempt in journal order; a session is told by its role.
    let attempt: Vec<(&str, Value)> = kinds
        .iter()
        .filter_map(|&(kind, data)| {
            let data = data.clone().unwrap_or_default();
            let shown = match kind {
                "session_created" if data["role"] != "center" => data["role"].clone(),
                "after_edit_check" => data,
                "fast_checks" => json!([data["outcome"], data["steps"]]),
                "result_handed_in" | "review_verdict" => Value::Null,
                _ => return None,
            };
            Some((kind, shown))
        })
        .collect();
    let steps = |lint: i32, rest: Value| {
        json!([
            {"step": "lint", "exit": lint},
            {"step": "unit check", "exit": rest},
            {"step": "wider", "exit": rest},
        ])
    };
    // Before the tests run, their step carries the name of the wider command.
    let want = [
        ("session_created", json!("executor")),
        ("after_edit_check", json!({"step": "lint", "exit": 3})),
        ("fast_checks", json!(["red", steps(3, Value::Null)])),
        ("after_edit_check", json!({"step": "lint", "exit": 0})),
        ("fast_checks", json!(["green", steps(0, json!(0))])),
        ("result_handed_in", Value::Null),
        ("session_created", json!("reviewer")),
        ("review_verdict", Value::Null),
    ];
    assert_eq!(attempt, want, "journal: {kinds:#?}\nturns: {turns:#?}");

    let commits = |kind: &str| {
        let found = kinds.iter().filter(|(found, _)| *found == kind);
        let data = found.filter_map(|(_, data)| data.as_ref());
        data.map(|data| data["commit"].clone()).collect::<Vec<_>>()
    };
    let checked = commits("fast_checks");
    assert_ne!(checked[0], checked[1], "{kinds:#?}");
    assert_eq!(commits("result_handed_in"), checked[1..], "{kinds:#?}");
    Ok(())
}
