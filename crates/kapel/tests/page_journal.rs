//! A served project answers the journal query for a unit with its entries in order (R-098).
#![cfg(target_os = "linux")]

use kapel_core::client::CoreLink;
use kapel_link::{Link, Page, Query};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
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
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The stand-in harness: it names its version and then holds its session open until its input closes.
const CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo "1.2.3 (Claude Code)"; exit 0; }
exec cat >/dev/null
"#;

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
fn the_journal_page_lists_the_queued_run_before_the_executor_session() -> R {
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
    git(&repo, &["init", "-q", "-b", "main"])?;
    git(&repo, &["add", "-A"])?;
    git(&repo, &["commit", "-q", "-m", "start"])?;
    // A child writes the script: no handle of this process can keep it busy when it is run.
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut sh = Command::new("sh");
    sh.args(["-c", write, "sh", CLAUDE]).arg(dir.join("bin/claude"));
    assert!(sh.status()?.success());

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
    let query = Query::Journal {
        project: Some("sample".into()),
        unit: Some("U-1".into()),
        before_seq: None,
    };
    let started = Instant::now();
    let page = loop {
        match link.page(&query) {
            Ok(Page::Journal(page))
                if page
                    .lines
                    .iter()
                    .any(|l| l.kind == "session_created" && l.role == "executor") =>
            {
                break page;
            }
            other if started.elapsed() > Duration::from_secs(60) => {
                let log = std::fs::read_to_string(dir.join("core.log"))?;
                return Err(format!("{log}\n{other:?}").into());
            }
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let lines = &page.lines;
    let at = |kind: &str, role: &str| lines.iter().position(|l| l.kind == kind && l.role == role);
    let queued = at("run_queued", "program").ok_or_else(|| format!("no run: {lines:#?}"))?;
    let created = at("session_created", "executor").ok_or("no session")?;
    assert!(queued < created && lines.is_sorted_by_key(|l| l.seq), "{lines:#?}");
    Ok(())
}
