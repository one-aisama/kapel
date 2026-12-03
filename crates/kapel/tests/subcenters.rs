//! Two sub-centers and a queue of three scopes go through serve with a stand-in claude program (R-016).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_journal::Event;
use kapel_model::UnitStatus;
use kapel_pages::tree::project_sessions;
use std::path::PathBuf;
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

/// A sub-center and the center only end their turns; the reviewer passes; the executor commits its unit's file.
const CLAUDE: &str = r#"#!/bin/sh
model="$*"
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$model" in
        *c1*) answer=ready ;;
        *)
            case "$line" in
                *VERDICT*) answer='VERDICT: pass\nfine' ;;
                *) u=$(basename "$PWD")
                    echo b > "$u.txt" && git add -A &&
                        git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
                    answer=done ;;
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

#[test]
fn two_subcenters_lead_their_lines_and_the_third_scope_starts_when_one_ends() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-subcenters-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    let mut plan = String::from("wave = 1\n");
    for n in 1..=3 {
        plan += &format!("[[item]]\nid = \"P-{n}\"\ntitle = \"t\"\nparent = [\"R-001\"]\nwave = 1\n");
        plan += &format!("[[unit]]\nid = \"U-{n}\"\nitem = \"P-{n}\"\ntitle = \"t\"\nwhat = \"w\"\n");
        plan += &format!("files = [\"U-{n}.txt\"]\nsize = 5\ncheck = \"test -f U-{n}.txt\"\n");
    }
    // The third unit waits for both: its line starts only when its own item has a sub-center.
    plan += "deps = [\"U-1\", \"U-2\"]\n";
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", &plan),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("a.txt", "a\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    let git = |args: &[&str]| {
        let mut git = Command::new("git");
        git.arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
        git.args(["-c", "commit.gpgsign=false"]).args(args).output()
    };
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "start"],
    ] {
        assert!(git(args)?.status.success(), "{args:?}");
    }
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
    let finished = |core: &Core| {
        let done = core.units().into_iter().filter(|u| u.status == Some(UnitStatus::Done));
        let reports = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "subcenter_report");
        done.count() == 3 && reports.count() == 3
    };
    let deadline = Instant::now() + Duration::from_secs(90);
    while !finished(&core) && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let records = core.events_after(0);
    let events: Vec<&Event> = records.iter().map(|r| r.event()).collect();
    let kinds: Vec<_> = events.iter().map(|e| (e.kind.as_str(), &e.data)).collect();
    assert!(finished(&core), "{kinds:#?}");

    let all = |kind: &str| {
        let found = events.iter().enumerate().filter(|(_, e)| e.kind == kind);
        found
            .map(|(at, e)| (at, e.data.clone().unwrap_or_default()))
            .collect::<Vec<_>>()
    };
    let (scopes, reports) = (all("subcenter_scope"), all("subcenter_report"));
    assert_eq!(scopes.len(), 3, "{kinds:#?}");
    // Two start before any report; the third only after one of them has ended.
    assert!(scopes[1].0 < reports[0].0 && reports[0].0 < scopes[2].0, "{kinds:#?}");
    let lines = all("active_started");
    let log = String::from_utf8(git(&["log", "--format=%s", "main"])?.stdout)?;
    for (n, (_, scope)) in (1..).zip(&scopes) {
        let owner = scope["owner"].as_str().ok_or("no owner")?;
        assert_eq!(scope["items"], serde_json::json!([format!("P-{n}")]));
        let unit = format!("U-{n}");
        let line = lines
            .iter()
            .find(|(at, data)| data["kind"] == "line" && events[*at].unit.as_ref() == Some(&unit));
        let (at, line) = line.ok_or("no line")?;
        assert_eq!(line["started_by"], owner, "{kinds:#?}");
        // The pages tree at the line's start: the center, its sub-center, the session of the line.
        let tree = project_sessions(&records[..=*at], "sample", 0).active;
        let center = tree.iter().filter(|node| node.number == "main-sample");
        let sub = center
            .flat_map(|node| &node.children)
            .filter(|node| node.number == owner);
        let mut sessions = sub.flat_map(|node| &node.children);
        assert!(sessions.any(|node| node.details.role == "executor"), "{tree:#?}");
        let report = reports.iter().find(|(_, data)| data["session"] == owner);
        let (_, report) = report.ok_or("no report")?;
        assert_eq!(report["reason"], "scope_done");
        assert_eq!(report["units_done"], serde_json::json!([unit]));
        let ended = |e: &&&Event| e.kind == "session_result" && e.who.session.as_deref() == Some(owner);
        assert!(events.iter().any(|e| ended(&e)), "{owner}: {kinds:#?}");
        let merged = format!("Merge {unit}");
        assert!(log.lines().any(|subject| subject == merged), "{log}");
    }
    Ok(())
}
