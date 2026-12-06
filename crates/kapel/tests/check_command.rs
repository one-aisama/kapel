//! A prose check is refused with its reason and the loop ends with units that hold commands, in a local run with a stand-in claude program (R-058, R-051).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_plan::parse_plan;
use kapel_wire::centerplan::with_cuts;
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
roles.center = { model = "c1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [
    { id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" },
    { id = "U-2", item = "P-1", title = "t", files = ["U-2.txt"], size = 10, check = "test -f U-2.txt", what = "w" },
]
"#;

/// The role comes from the --model argument, the unit from the folder. U-1 never commits and gets stuck, U-2 passes
/// its review with one finding. The center answers each case with a prose check first, then (when the same session
/// is told it was refused) with a command, and after that with a rework. Units made later never end.
const CLAUDE: &str = r#"#!/bin/sh
model="$*"
folder="${PWD##*/}"
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    part='{\"title\":\"a\",\"what\":\"w\",\"files\":[\"b.txt\"],\"size\":5'
    case "$model" in
        *c1*)
            case "$line" in *'You are a sub-center'*) sub=1 ;; esac
            case "$sub" in
                1) answer='left to the center' ;;
                *)
                    case "$line" in *'not accepted'*) ;; *'accepts only DECISION: edit'*) kind=edit ;; *) kind=cut ;; esac
                    n=$(cat "$0.$kind" 2>/dev/null || echo 0)
                    echo $((n + 1)) > "$0.$kind"
                    edit='DECISION: edit\n{\"small\":true,\"title\":\"t\",\"what\":\"w\",\"files\":[\"d.txt\"],\"size\":3,\"check\":\"'
                    answer='DECISION: rework\n{\"note\":\"again\"}'
                    case "$kind$n" in
                        edit0) answer="$edit"'the file d exists\"}' ;;
                        edit1) answer="$edit"'test -f d.txt\"}' ;;
                        cut0) answer='DECISION: cut\n{\"reason\":\"r\",\"parts\":['"$part"',\"check\":\"the file exists\"},'"$part"',\"check\":\"it is there\"}]}' ;;
                        cut1) answer='DECISION: cut\n{\"reason\":\"r\",\"parts\":['"$part"'},'"$part"',\"check\":\"test -f b.txt\"}]}' ;;
                    esac ;;
            esac ;;
        *)
            case "$line" in
                *VERDICT*) answer='VERDICT: pass\nfine'
                    [ "$folder" != U-2 ] || [ -e "$0.found" ] || answer="$answer"'\nFINDING: d.txt | 3 | name it | test -f d.txt'
                    : > "$0.found" ;;
                *)
                    [ "$folder" != U-2 ] || { echo x > U-2.txt && git add -A &&
                        git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1; }
                    [ "$folder" = U-1 ] || [ "$folder" = U-2 ] || continue
                    answer=done ;;
            esac ;;
    esac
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

/// Runs git in `repo`, which must succeed.
fn git(repo: &Path, args: &[&str]) -> R {
    let mut git = Command::new("git");
    git.arg("-C").arg(repo);
    git.args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
    let output = git.args(["-c", "commit.gpgsign=false"]).args(args).output()?;
    assert!(output.status.success(), "git {args:?}: {output:?}");
    Ok(())
}

#[test]
fn a_prose_check_is_refused_and_units_hold_commands() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-check-command-{}", std::process::id())));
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
    let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
    let view = |core: &Core| with_cuts(&plan, core.events_after(0), "sample");
    let reached = |core: &Core| {
        let ids: Vec<_> = view(core).units.into_iter().map(|unit| unit.id).collect();
        ["U-1-1", "U-1-2", "U-2-F1"]
            .iter()
            .all(|id| ids.iter().any(|have| have == id))
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut turns = Vec::new();
    while !reached(&core) && Instant::now() < deadline {
        let results = format!("{:?}", driver.turn(&mut core));
        if results != "[]" {
            turns.push(results);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let kinds: Vec<_> = events.iter().map(|e| (e.kind.as_str(), &e.unit, &e.data)).collect();
    assert!(reached(&core), "journal: {kinds:#?}\nturns: {turns:#?}");

    let refused: Vec<_> = events.iter().filter(|e| e.kind == "center_decision_refused").collect();
    let reasons: Vec<String> = refused
        .iter()
        .filter_map(|e| Some(e.data.as_ref()?["reason"].as_str()?.to_string()))
        .collect();
    assert_eq!(reasons.len(), 2, "{kinds:#?}");
    assert!(
        reasons.iter().all(|reason| reason.contains("check must be a command")),
        "{reasons:?}"
    );
    assert!(
        reasons.iter().any(|reason| reason.starts_with("part 0: ")),
        "{reasons:?}"
    );

    let units = view(&core).units;
    let check = |id: &str| units.iter().find(|unit| unit.id == id).map(|unit| unit.check.clone());
    // The blank check of the first part is the cut unit's check.
    assert_eq!(check("U-1-1").as_deref(), Some("test -f b.txt"));
    assert_eq!(check("U-1-2").as_deref(), Some("test -f b.txt"));
    assert_eq!(check("U-2-F1").as_deref(), Some("test -f d.txt"));
    assert!(
        units.iter().all(|unit| unit.check.starts_with("test -f ")),
        "{units:#?}"
    );
    // Two plan units and what the two answers with commands made: no more.
    assert!(units.len() <= 5, "{units:#?}");
    Ok(())
}
