//! The Attempt page of a served project shows the gate step of a unit while its gate runs (R-104).
#![cfg(target_os = "linux")]

use kapel_core::client::CoreLink;
use kapel_link::StepState::{Current, Done, Pending};
use kapel_link::{AttemptPage, Link, Page, Query, TestState};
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

/// Asks for the Attempt page of the unit until `ready` accepts it.
fn page(link: &mut CoreLink, ready: impl Fn(&AttemptPage) -> bool) -> R<AttemptPage> {
    let query = Query::ProjectAttempt {
        project: "sample".to_owned(),
        unit: "U-1".to_owned(),
    };
    let started = Instant::now();
    loop {
        let answer = link.page(&query);
        if let Ok(Page::ProjectAttempt(attempt)) = &answer
            && ready(attempt)
        {
            return Ok(attempt.clone());
        }
        if started.elapsed() > Duration::from_secs(50) {
            return Err(format!("the page did not get there: {answer:#?}").into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_attempt_page_shows_the_gate_step_of_a_unit_while_its_gate_waits() -> R {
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
    setup.args(["-c", SETUP, "sh", CLAUDE]).current_dir(&repo);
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
    let waiting = |a: &AttemptPage| gate_is(Current)(a) && a.tests.iter().any(|t| t.state == TestState::Running);
    let attempt = page(&mut link, waiting).map_err(explained)?;
    let steps: Vec<_> = attempt.steps.iter().map(|s| s.state).collect();
    assert_eq!(steps, [Done, Done, Done, Current, Pending], "{attempt:#?}");

    // The gate is let go and ends before the program is stopped, so no waiting step is left behind.
    for clone in std::fs::read_dir(dir.join("units"))? {
        let clone = clone?;
        if clone.file_name().to_string_lossy().starts_with("gate-U-1-") {
            std::fs::write(clone.path().join("go"), "")?;
        }
    }
    page(&mut link, gate_is(Done)).map_err(explained)?;
    Ok(())
}
