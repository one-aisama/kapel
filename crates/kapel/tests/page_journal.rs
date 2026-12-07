//! The journal page of a served project: the path of a unit in order, entry fields, no secret (R-098, R-100, R-102).
#![cfg(target_os = "linux")]

use kapel_core::client::CoreLink;
use kapel_link::{JournalLine, Link, Page, Query};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type R = Result<(), Box<dyn std::error::Error>>;

/// A secret of the serving environment.
const SECRET: &str = "auto-value-2468135";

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
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The stand-in harness: it names its version, shows the secret in its init line, then edits and hands in, or reviews.
const CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo "1.2.3 (Claude Code)"; exit 0; }
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","claude_code_version":"1.2.3","capabilities":["'"$MY_API_TOKEN"'"]}'
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *)
            printf '%s\n' '{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t","name":"Edit","input":{}}]}}'
            echo b > b.txt && git add -A &&
                git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
            answer=done ;;
    esac
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}'
done
"#;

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

fn now_ms() -> Result<u128, std::time::SystemTimeError> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())
}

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
fn the_journal_page_lists_the_path_of_a_unit_to_the_merge_in_order() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-journal-{}", std::process::id()));
    let mut served = Served(None, dir.clone());
    let repo = dir.join("repo");
    for folder in [repo.join(".kapel"), dir.join("kapel"), dir.join("bin")] {
        std::fs::create_dir_all(folder)?;
    }
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("a.txt", "a\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    std::fs::write(dir.join("kapel/config.toml"), "usage_assumed_percent = 10")?;
    let stack = Command::new("sh").args(["-c", STACK]).current_dir(&repo).status()?;
    assert!(stack.success());
    git(&repo, &["init", "-q", "-b", "main"])?;
    git(&repo, &["add", "-A"])?;
    git(&repo, &["commit", "-q", "-m", "start"])?;
    // A child writes the script: no handle of this process can keep it busy when it is run.
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut sh = Command::new("sh");
    sh.args(["-c", write, "sh", CLAUDE]).arg(dir.join("bin/claude"));
    assert!(sh.status()?.success());

    let before = now_ms()?;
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
        .env("MY_API_TOKEN", SECRET)
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()?;
    served.0 = Some(child);

    let mut link = CoreLink::new(socket, Duration::from_secs(5));
    let query = Query::Journal {
        project: Some("sample".into()),
        unit: Some("U-1".into()),
        before_seq: None,
    };
    let started = Instant::now();
    let page = loop {
        match link.page(&query) {
            Ok(Page::Journal(page)) if page.lines.iter().any(|l| l.kind == "merge_finished") => {
                break page;
            }
            other if started.elapsed() > Duration::from_secs(60) => {
                let log = std::fs::read_to_string(dir.join("core.log"))?;
                return Err(format!("{log}\n{other:?}").into());
            }
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let after = now_ms()?;
    let lines = &page.lines;
    // The path of the unit in page order: run, session, edit, hand-in, review, gate and merge.
    let next = |from: usize, kind: &str, role: &str| {
        let found = lines.iter().skip(from).position(|l| l.kind == kind && l.role == role);
        found
            .map(|i| from + i + 1)
            .ok_or_else(|| format!("no {role} {kind} after line {from}: {lines:#?}"))
    };
    let mut from = 0;
    for (kind, role) in [
        ("run_queued", "program"),
        ("session_created", "executor"),
        ("run_started", "program"),
        ("session_init", "executor"),
        ("tool_call", "executor"),
        ("result_handed_in", "executor"),
    ] {
        from = next(from, kind, role)?;
    }
    // The review and the gate run at the same time: each follows the hand-in, in either order.
    let review = next(from, "session_init", "reviewer")?;
    from = next(from, "unit_gate_ran", "program")?.max(review);
    for (kind, role) in [
        ("gate_result", "program"),
        ("review_verdict", "reviewer"),
        ("merged", "program"),
        ("merge_finished", "program"),
    ] {
        from = next(from, kind, role)?;
    }
    assert!(
        lines.is_sorted_by_key(|l| l.seq) && lines.is_sorted_by_key(|l| l.at_ms),
        "{lines:#?}"
    );
    // The stand-in sends no time: every time falls inside the span of this test.
    assert!(
        lines.iter().all(|l| (before..=after).contains(&u128::from(l.at_ms))),
        "{lines:#?}"
    );
    let of = |kind: &str| {
        let found: Vec<&JournalLine> = lines.iter().filter(|l| l.kind == kind).collect();
        assert!(!found.is_empty(), "no {kind}: {lines:#?}");
        found
    };
    let queued = lines.iter().position(|l| l.kind == "run_queued").ok_or("no run")?;
    assert!(lines[queued..].iter().all(|l| l.attempt == Some(1)), "{lines:#?}");
    for kind in [
        "session_init",
        "session_started",
        "rules_loaded",
        "tool_call",
        "session_result",
        "result_handed_in",
    ] {
        for l in of(kind) {
            assert_eq!(l.harness.as_deref(), Some("claude-code 1.2.3"), "{l:?}");
            assert_eq!(l.model.as_deref(), Some("m1"), "{l:?}");
            assert_eq!(l.device.as_deref(), Some("local"), "{l:?}");
            assert!(l.session.is_some() && l.package_version.is_some(), "{l:?}");
        }
    }
    // Before its init a session has no known harness version.
    for l in of("session_created") {
        assert_eq!(l.harness.as_deref(), Some("claude-code"), "{l:?}");
        assert_eq!(l.model.as_deref(), Some("m1"), "{l:?}");
        assert_eq!(l.device.as_deref(), Some("local"), "{l:?}");
        assert!(l.session.is_some() && l.package_version.is_some(), "{l:?}");
    }
    for kind in ["run_queued", "run_started", "run_finished"] {
        assert!(of(kind).iter().all(|l| l.run.as_deref() == Some("1")), "{lines:#?}");
    }
    assert!(
        of("run_finished").iter().all(|l| l.outcome.as_deref() == Some("green")),
        "{lines:#?}"
    );

    let whole = Query::Journal {
        project: None,
        unit: None,
        before_seq: None,
    };
    let whole = link.page(&whole).map_err(|e| format!("{e:?}"))?;
    let shown = format!("{}{}", serde_json::to_string(&page)?, serde_json::to_string(&whole)?);
    let text = std::fs::read_to_string(&journal)?;
    assert!(
        !text.contains(SECRET) && !shown.contains(SECRET),
        "the secret value got out"
    );
    // The value did reach the program: the journal holds its reference.
    assert!(text.contains("secret:MY_API_TOKEN"), "{text}");
    Ok(())
}
