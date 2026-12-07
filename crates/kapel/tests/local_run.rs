//! A unit goes from give-out to Done in a local run with a stand-in claude program (R-015, R-057, R-058, R-077, R-091).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel::wire_versions::answer_version;
use kapel_core::core::Core;
use kapel_journal::state::STATUS_KIND;
use kapel_model::UnitStatus;
use kapel_project::localproject::parse_project;
use kapel_wire::versions::channels_from_journal;
use kapel_wire::word::record_word;
use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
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
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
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

/// How many events of `kind` the journal holds.
fn of_kind_count(core: &Core, kind: &str) -> usize {
    core.events_after(0).iter().filter(|r| r.event().kind == kind).count()
}

#[test]
fn a_unit_goes_from_give_out_to_done() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-local-run-{}", std::process::id())));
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
    let done = |core: &Core| {
        let mut units = core.units().into_iter();
        units.any(|unit| unit.id == "U-1" && unit.status == Some(UnitStatus::Done))
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut turns = Vec::new();
    while !done(&core) && Instant::now() < deadline {
        let results = format!("{:?}", driver.turn(&mut core));
        if results != "[]" {
            turns.push(results);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let kinds: Vec<_> = events.iter().map(|e| (e.kind.as_str(), &e.data)).collect();
    assert!(done(&core), "journal: {kinds:#?}\nturns: {turns:#?}");

    // Where the first event of this kind (and, for a session, of this role) is, with its data.
    let find = |kind: &str, role: Option<&str>| {
        let found = events.iter().enumerate().find_map(|(at, e)| {
            let data = e.data.clone().unwrap_or_default();
            (e.kind == kind && role.is_none_or(|role| data["role"] == role)).then_some((at, data))
        });
        found.ok_or_else(|| format!("no {kind} {role:?} in the journal: {kinds:#?}"))
    };
    let executor = find("session_created", Some("executor"))?;
    let handed_in = find("result_handed_in", None)?;
    let reviewer = find("session_created", Some("reviewer"))?;
    let verdict = find("review_verdict", None)?;
    let merged = find("merged", None)?;
    let taken = find("snapshot_taken", None)?;
    let green = find("snapshot_green", None)?;
    let done_at = events
        .iter()
        .position(|e| {
            e.kind == STATUS_KIND
                && e.unit.as_deref() == Some("U-1")
                && e.data.as_ref().is_some_and(|d| d["status"] == "done")
        })
        .ok_or("no Done status in the journal")?;
    let order = [
        executor.0,
        handed_in.0,
        reviewer.0,
        verdict.0,
        merged.0,
        taken.0,
        green.0,
        done_at,
    ];
    assert!(order.is_sorted(), "{order:?}: {kinds:#?}");
    let number = |data: &serde_json::Value| data["number"].as_str().and_then(|n| n.parse::<u64>().ok());
    assert!(number(&executor.1).is_some() && number(&reviewer.1) > number(&executor.1));
    assert_eq!(verdict.1["accepted"], true);

    let subjects = git(&repo, &["log", "--format=%s", "main"])?;
    assert!(subjects.lines().any(|subject| subject == "Merge U-1"), "{subjects}");
    git(&repo, &["cat-file", "-e", "main:b.txt"])?;

    let devices = events
        .iter()
        .filter(|e| e.kind == "device_added" && e.device.as_deref() == Some("local"));
    assert_eq!(devices.count(), 1, "{kinds:#?}");

    let head = git(&repo, &["rev-parse", "main"])?;
    let of_kind = |kind: &str| events.iter().filter(|e| e.kind == kind).collect::<Vec<_>>();
    let published = of_kind("version_published");
    assert_eq!(published.len(), 1, "{kinds:#?}");
    let data = published[0].data.clone().unwrap_or_default();
    assert_eq!(
        (data["version"].as_str(), data["commit"].as_str()),
        (Some("0.1.0"), Some(head.trim()))
    );
    let items = of_kind("inbox_item_added");
    assert_eq!(items.len(), 1, "{kinds:#?}");
    assert_eq!(items[0].data.clone().unwrap_or_default()["kind"], "version_release");

    let served = parse_project(PROJECT)?;
    let plan = kapel_plan::parse_plan("wave = 1\n").map_err(|e| format!("{e:?}"))?;
    let released = |core: &Core| of_kind_count(core, "version_released");
    assert!(answer_version(&mut core, &served, &repo, &plan, "0.1.0", &Default::default()).is_err());
    assert_eq!(released(&core), 0);
    let subject = Subject {
        project: "sample".into(),
        target: "0.1.0".into(),
    };
    let word = OwnerWord::new(
        WordKind::Version,
        "yes".into(),
        subject,
        1,
        Some(Verdict::Yes),
        None,
        None,
    )
    .map_err(|e| format!("{e:?}"))?;
    record_word(&mut core, &word)?;
    let sentence = answer_version(&mut core, &served, &repo, &plan, "0.1.0", &Default::default())?;
    assert!(sentence.contains("released"), "{sentence}");
    assert_eq!(released(&core), 1);
    let channels = channels_from_journal(core.events_after(0), "sample")?;
    assert_eq!(
        channels.stable.iter().map(ToString::to_string).collect::<Vec<_>>(),
        ["0.1.0"]
    );
    Ok(())
}
