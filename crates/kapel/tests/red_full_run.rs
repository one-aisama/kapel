//! A red full run rolls the guilty unit back and its fix unit is given out, with a stand-in claude (R-078, R-079, R-041).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_model::UnitStatus;
use kapel_plan::parse_plan;
use kapel_wire::centercase::open_cases;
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
gate = [{ name = "a", run = "test -f a.txt", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [
  { id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" },
  { id = "U-2", item = "P-1", title = "t", deps = ["U-1"], files = ["c.txt"], size = 10, check = "test -f c.txt", what = "w" },
]
"#;

/// The reviewer is the session whose prompt names the verdict; any other prompt gets the work done.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *)
            if test -f b.txt; then git rm -q b.txt && echo c > c.txt; else echo b > b.txt; fi &&
                git add -A &&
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
fn a_red_full_run_rolls_the_guilty_unit_back() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-red-full-run-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("a.txt", "a\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    git(&repo, &["init", "-q", "-b", "main"])?;
    git(&repo, &["add", "-A"])?;
    git(&repo, &["commit", "-q", "-m", "start"])?;
    let claude = dir.0.join("claude");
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
    let status = |core: &Core, id: &str| {
        core.units()
            .into_iter()
            .find(|unit| unit.id == id)
            .and_then(|u| u.status)
    };
    let count = |core: &Core, kind: &str| core.events_after(0).iter().filter(|r| r.event().kind == kind).count();
    let deadline = Instant::now() + Duration::from_secs(120);
    // The fix unit is given out once a session has it or has already passed it on.
    let given_out = |core: &Core| {
        use UnitStatus::{AtGate, Done, InMergeQueue, Merged, Running};
        matches!(
            status(core, "U-2-fix"),
            Some(Running | AtGate | InMergeQueue | Merged | Done)
        )
    };
    while (status(&core, "U-2") != Some(UnitStatus::RolledBack)
        || count(&core, "fix_unit_needed") == 0
        || !given_out(&core))
        && Instant::now() < deadline
    {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let kinds: Vec<_> = events
        .iter()
        .map(|e| (e.kind.as_str(), e.unit.as_deref(), &e.data))
        .collect();
    assert_eq!(status(&core, "U-2"), Some(UnitStatus::RolledBack), "{kinds:#?}");
    assert_eq!(status(&core, "U-1"), Some(UnitStatus::Done), "{kinds:#?}");
    assert!(given_out(&core), "{kinds:#?}");
    for kind in [
        "snapshot_red",
        "snapshot_bisected",
        "unit_rolled_back",
        "fix_unit_needed",
    ] {
        assert_eq!(count(&core, kind), 1, "{kind}: {kinds:#?}");
    }
    let data_of = |kind: &str| {
        let found = events.iter().find(|e| e.kind == kind);
        found.map(|e| (e.unit.as_deref(), e.data.clone().unwrap_or_default()))
    };
    let (_, red) = data_of("snapshot_red").ok_or("no snapshot_red")?;
    let (guilty, _) = data_of("snapshot_bisected").ok_or("no snapshot_bisected")?;
    let (_, rolled) = data_of("unit_rolled_back").ok_or("no unit_rolled_back")?;
    assert_eq!(guilty, Some("U-2"));
    let needed = events.iter().find(|e| e.kind == "fix_unit_needed");
    let project = &needed.ok_or("no fix_unit_needed")?.project;
    let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
    let cases = open_cases(core.events_after(0), project, &plan);
    assert!(cases.iter().all(|case| case.unit != "U-2"), "{cases:?} {kinds:#?}");
    assert!(
        red["number"].is_u64() && rolled["snapshot"] == red["number"],
        "{kinds:#?}"
    );
    // Only a green snapshot head gets a version (R-080).
    let heads = |kind: &str| {
        let found = events.iter().filter(|e| e.kind == kind);
        found
            .filter_map(|e| e.data.as_ref()?["head"].as_str())
            .collect::<Vec<_>>()
    };
    let published: Vec<&str> = events
        .iter()
        .filter(|e| e.kind == "version_published")
        .filter_map(|e| e.commit.as_deref())
        .collect();
    let (reds, greens) = (heads("snapshot_red"), heads("snapshot_green"));
    assert!(reds.iter().all(|head| !published.contains(head)), "{kinds:#?}");
    assert!(!greens.is_empty(), "{kinds:#?}");
    for head in greens {
        assert_eq!(published.iter().filter(|c| **c == head).count(), 1, "{kinds:#?}");
    }
    let revert = rolled["revert"].as_str().ok_or("no revert")?;
    git(&repo, &["merge-base", "--is-ancestor", revert, "main"])?;
    let done_of = |unit: &str| {
        let moved = |e: &&&kapel_journal::Event| {
            e.unit.as_deref() == Some(unit) && e.data.as_ref().is_some_and(|d| d["status"] == "done")
        };
        events.iter().filter(moved).count()
    };
    assert_eq!(done_of("U-2"), 0, "{kinds:#?}");
    git(&repo, &["cat-file", "-e", "main:b.txt"])?;
    assert!(
        git(&repo, &["ls-tree", "--name-only", "main"])?
            .lines()
            .all(|name| name != "c.txt")
    );
    Ok(())
}
