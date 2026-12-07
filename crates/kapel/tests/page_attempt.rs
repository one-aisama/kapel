//! The Attempt and Run pages of a served project show the running test of a unit, then the outcome (R-104).
#![cfg(target_os = "linux")]

use kapel_core::client::CoreLink;
use kapel_journal::state::STATUS_KIND;
use kapel_journal::{Recorded, read_all};
use kapel_link::StepState::{Current, Done, Pending};
use kapel_link::{AttemptPage, Link, Page, Query, RunPage, TestRow, TestState};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The first gate step waits for the file `go`, but only in the clone of the unit gate.
const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
gate = [{ name = "wait", run = 'case "$PWD" in */gate-U-1-*) while [ ! -e go ]; do sleep 0.05; done ;; esac', timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The stand-in harness: it names its version, then reviews, or does the work and hands it in.
const CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo "1.2.3 (Claude Code)"; exit 0; }
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","claude_code_version":"1.2.3","capabilities":[]}'
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *)
            echo b > b.txt && git add -A &&
                git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
            answer=done ;;
    esac
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}'
done
"#;

/// Makes the repository and writes the stand-in; a child writes it, so no handle of this process keeps it busy.
const SETUP: &str = r#"printf '%s' "$1" > ../bin/claude && chmod +x ../bin/claude && git init -q -b main &&
    git add -A && git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start"#;

/// A stack with nothing to find, so the analysis of the default system has something to read.
const STACK: &str = r#"mkdir -p node_modules/.bin && echo '{}' > package.json &&
    echo '#!/bin/sh' > node_modules/.bin/eslint && chmod +x node_modules/.bin/eslint"#;

/// The served program and its temp folder; both go away also after a failed assert.
struct Served(Option<Child>, PathBuf);

impl Drop for Served {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            drop(child.kill());
            drop(child.wait());
        }
        drop(std::fs::remove_dir_all(&self.1));
    }
}

/// Asks for the Attempt page of the unit and the Run page of its latest run until `ready` accepts them.
fn pages(link: &mut CoreLink, ready: impl Fn(&AttemptPage, &RunPage) -> bool) -> R<(AttemptPage, RunPage)> {
    let project = || "sample".to_owned();
    let started = Instant::now();
    loop {
        let unit = "U-1".to_owned();
        let attempt = link.page(&Query::ProjectAttempt {
            project: project(),
            unit,
        });
        if let Ok(Page::ProjectAttempt(attempt)) = &attempt
            && let Some(run) = attempt.runs.last().map(|run| run.id.clone())
            && let Ok(Page::ProjectRun(run)) = link.page(&Query::ProjectRun {
                project: project(),
                run,
            })
            && ready(attempt, &run)
        {
            return Ok((attempt.clone(), run));
        }
        if started.elapsed() > Duration::from_secs(50) {
            return Err(format!("the pages did not get there: {attempt:#?}").into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The data of the journal entries of one kind, in order.
fn data(entries: &[Recorded], kind: &str) -> Vec<Value> {
    let own = entries.iter().map(Recorded::event).filter(|e| e.kind == kind);
    own.filter_map(|e| e.data.clone()).collect()
}

fn states(tests: &[TestRow]) -> Vec<(&str, TestState)> {
    tests.iter().map(|t| (t.name.as_str(), t.state)).collect()
}

#[test]
fn the_attempt_and_run_pages_show_the_running_test_of_a_unit_and_then_the_outcome() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-attempt-{}", std::process::id()));
    let mut served = Served(None, dir.clone());
    let repo = dir.join("repo");
    for folder in [repo.join(".kapel"), dir.join("kapel"), dir.join("bin")] {
        std::fs::create_dir_all(folder)?;
    }
    for (file, text) in [
        ("repo/.kapel/project.toml", PROJECT),
        ("repo/plan.toml", PLAN),
        ("repo/reqs.md", "### R-001 One\n- What: a thing\n"),
        ("kapel/config.toml", "usage_assumed_percent = 10"),
    ] {
        std::fs::write(dir.join(file), text)?;
    }
    let mut setup = Command::new("sh");
    setup
        .args(["-c", &format!("{STACK} && {SETUP}"), "sh", CLAUDE])
        .current_dir(&repo);
    assert!(setup.status()?.success());

    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let path = std::env::var("PATH")?;
    let log = std::fs::File::create(dir.join("core.log"))?;
    let child = Command::new(env!("CARGO_BIN_EXE_kapel"))
        .arg("serve")
        .arg("--journal")
        .arg(&journal)
        .arg("--socket")
        .arg(&socket)
        .arg("--project")
        .arg(&repo)
        .env("PATH", format!("{}:{path}", dir.join("bin").display()))
        .env("HOME", &dir)
        .env("XDG_CONFIG_HOME", &dir)
        .env("XDG_DATA_HOME", dir.join("data"))
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()?;
    served.0 = Some(child);
    let mut link = CoreLink::new(socket, Duration::from_secs(5));
    // A page that never gets there is explained by the log of the program and its journal.
    let explained = |error| {
        let read = |path| std::fs::read_to_string(path).unwrap_or_default();
        format!("{error}\n{}\n{}", read(dir.join("core.log")), read(journal.clone()))
    };

    let gate_is = |state| move |a: &AttemptPage| a.steps.iter().any(|s| s.step == "Gate" && s.state == state);
    // A running test says that the clone of the gate is there and its step has been started.
    let running = |tests: &[TestRow]| tests.iter().any(|t| t.state == TestState::Running);
    let waiting = |a: &AttemptPage, r: &RunPage| gate_is(Current)(a) && running(&a.tests) && running(&r.tests);
    let (attempt, run) = pages(&mut link, waiting).map_err(explained)?;
    let steps: Vec<_> = attempt.steps.iter().map(|s| s.state).collect();
    assert_eq!(steps, [Done, Done, Done, Current, Pending], "{attempt:#?}");
    let shown = [
        ("wait", TestState::Running),
        ("system check secret-search-gate", TestState::Pending),
        ("system check dependency-audit-gate", TestState::Pending),
        ("system check dependency-age-gate", TestState::Pending),
        ("system check static-analysis-gate", TestState::Pending),
        ("system check locked-build-gate", TestState::Pending),
        ("system check licence-check-gate", TestState::Pending),
        ("unit check", TestState::Pending),
    ];
    assert_eq!(states(&attempt.tests), shown, "{attempt:#?}");
    assert_eq!(states(&run.tests), shown, "{run:#?}");
    assert_eq!((run.unit.as_deref(), run.state.as_str()), (Some("U-1"), "running"));
    // The same names and the same running one as the journal has.
    let entries = read_all(&journal)?.events;
    let planned = json!({"tests": ["wait", "system check secret-search-gate", "system check dependency-audit-gate", "system check dependency-age-gate", "system check static-analysis-gate", "system check locked-build-gate", "system check licence-check-gate", "unit check"]});
    assert_eq!(data(&entries, "gate_tests_planned"), [planned]);
    assert_eq!(data(&entries, "gate_test_started"), [json!({"test": "wait"})]);

    // The gate is let go, and the unit gets to its end.
    for clone in std::fs::read_dir(dir.join("units"))? {
        let clone = clone?;
        if clone.file_name().to_string_lossy().starts_with("gate-U-1-") {
            std::fs::write(clone.path().join("go"), "")?;
        }
    }
    let gate = run.id;
    let done = |a: &AttemptPage, _: &RunPage| a.status.as_deref() == Some("done");
    let (attempt, run) = pages(&mut link, done).map_err(explained)?;
    // The latest run is the merge gate, listed after the unit gate.
    let before = attempt.runs.iter().rev().nth(1);
    assert_eq!(before.map(|r| &r.id), Some(&gate), "{attempt:#?}");
    assert!(attempt.steps.iter().all(|s| s.state == Done), "{attempt:#?}");
    let passed = [
        ("wait", TestState::Passed),
        ("system check secret-search-gate", TestState::Passed),
        ("system check dependency-audit-gate", TestState::Passed),
        ("system check dependency-age-gate", TestState::Passed),
        ("system check static-analysis-gate", TestState::Passed),
        ("system check locked-build-gate", TestState::Passed),
        ("system check licence-check-gate", TestState::Passed),
        ("unit check", TestState::Passed),
    ];
    assert_eq!(states(&attempt.tests), passed, "{attempt:#?}");
    assert_eq!(states(&run.tests), passed, "{run:#?}");
    let outcome = (run.state.as_str(), run.outcome.as_deref());
    assert_eq!(outcome, ("finished", Some("green")), "{run:#?}");
    // The same results, outcome and status as the journal has.
    let entries = read_all(&journal)?.events;
    let results = json!([
        {"name": "wait", "exit": 0},
        {"name": "system check secret-search-gate", "exit": 0},
        {"name": "system check dependency-audit-gate", "exit": 0},
        {"name": "system check dependency-age-gate", "exit": 0},
        {"name": "system check static-analysis-gate", "exit": 0},
        {"name": "system check locked-build-gate", "exit": 0},
        {"name": "system check licence-check-gate", "exit": 0},
        {"name": "unit check", "exit": 0},
    ]);
    assert_eq!(data(&entries, "gate_tests_finished"), [json!({"tests": results})]);
    let finished = entries
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "run_finished" && e.run.as_deref() == Some(gate.as_str()));
    let outcomes: Vec<_> = finished.filter_map(|e| e.outcome.map(|o| o.label())).collect();
    assert_eq!(outcomes, ["green"]);
    let statuses = data(&entries, STATUS_KIND);
    assert_eq!(statuses.last().map(|d| &d["status"]), Some(&json!("done")));
    Ok(())
}
