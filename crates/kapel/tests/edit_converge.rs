//! The loop of review findings ends: edit units from them, also cut ones, make no further edit units (R-051, R-058).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_model::UnitStatus;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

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
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["U-1.txt"], size = 10, check = "test -f U-1.txt", what = "w" }]
"#;

/// Every review, of one unit or of a batch, passes with four findings; the center makes an edit unit of each
/// proposal it is asked about and cuts the stuck unit into two parts; the executor commits the file named after its
/// folder, but hands nothing in for the first edit unit, which so gets stuck.
const CLAUDE: &str = r#"#!/bin/sh
model="$*"
f='\nFINDING: a.txt | 3 | name it | test -f a.txt'
pass='VERDICT: pass\nfine'"$f$f$f$f"
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    case "$model" in
        *c1*) case "$line" in
            *'The finding:'*)
            id=$(printf '%s' "$line" | sed 's/.*The finding: {[^}]*\(U-1-F[0-9]*\).*/\1/')
            answer='DECISION: edit\n{\"small\":true,\"title\":\"t\",\"what\":\"w\",\"files\":[\"'"$id"'.txt\"],\"size\":3,\"check\":\"test -f '"$id"'.txt\"}' ;;
            *)
                parts=
                for p in U-1-F1-1 U-1-F1-2; do
                    parts="$parts"',{\"title\":\"t\",\"what\":\"w\",\"files\":[\"'"$p"'.txt\"],\"size\":1,\"check\":\"test -f '"$p"'.txt\"}'
                done
                answer='DECISION: cut\n{\"reason\":\"r\",\"parts\":['"${parts#,}"']}' ;;
        esac ;;
        *) case "$line" in
            *'## UNIT'*)
                answer=
                for unit in $(printf '%s' "$line" | grep -o '## UNIT U-1[-F0-9]*' | cut -c9-); do
                    answer="$answer"'UNIT '"$unit"'\n'"$pass"'\n'
                done ;;
            *VERDICT*) answer=$pass ;;
            *) [ "${PWD##*/}" = U-1-F1 ] ||
                { echo x > "${PWD##*/}.txt" && git add -A &&
                    git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work; } || exit 1
                answer=done ;;
        esac ;;
    esac
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}'
done
"#;

/// Builds the temp project and the stand-in; a child writes the script, so this process never holds it open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && printf '%s' "$4" > "$1/claude" && chmod +x "$1/claude" &&
cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && echo a > a.txt && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn count(core: &Core, kind: &str) -> usize {
    let events = core.events_after(0).iter().map(|r| r.event());
    events.filter(|e| e.kind == kind).count()
}

/// A fresh temp project of `project`, its journal and the options that serve it.
fn start(name: &str, project: &str) -> Result<(Dir, Core, ServeOptions), Box<dyn std::error::Error>> {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-{name}-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir.0).args([project, PLAN, CLAUDE]);
    assert!(sh.status()?.success());
    let core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: "usage_assumed_percent = 10".into(),
        claude: dir.0.join("claude").to_string_lossy().into_owned(),
    };
    Ok((dir, core, options))
}

#[test]
fn findings_of_edit_units_and_of_parts_of_a_cut_one_end_in_the_notes() -> Result<(), Box<dyn std::error::Error>> {
    // Declared first: it is removed after the driver has killed its sessions.
    let (_dir, mut core, options) = start("edit-converge", PROJECT)?;
    let mut driver = build_driver(&mut core, options)?;
    let done = |core: &Core| {
        let units = core.units();
        units.iter().filter(|u| u.status == Some(UnitStatus::Done)).count()
    };
    // One note of the original, four of each uncut edit unit and four of each part of the cut one.
    let reached = |core: &Core| done(core) == 5 && count(core, "project_note") >= 17;
    let deadline = Instant::now() + Duration::from_secs(120);
    while !reached(&core) && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(reached(&core), "journal: {:#?}", core.events_after(0));
    // The loop is idle: more turns add nothing to what is counted below.
    for _ in 0..40 {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }

    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let made = core.units().into_iter().filter(|u| u.id.starts_with("U-1-")).count();
    assert_eq!(made, 5, "{events:#?}");
    assert_eq!(count(&core, "edit_unit_added"), 3, "{events:#?}");
    assert_eq!(count(&core, "project_note"), 17, "{events:#?}");
    for part in ["U-1-F1-1", "U-1-F1-2"] {
        let notes = events
            .iter()
            .filter(|e| e.kind == "project_note" && e.unit.as_deref() == Some(part));
        assert_eq!(notes.count(), 4, "{part}: {events:#?}");
    }
    let proposed = events.iter().filter(|e| e.kind == "edit_proposed");
    let origins: Vec<_> = proposed
        .filter_map(|e| e.data.as_ref()?["origin_unit"].as_str())
        .collect();
    assert_eq!(origins, ["U-1"; 3], "{events:#?}");
    // Each edit unit is given out, and only after its origin unit has merged.
    let at = |kind: &str, unit: Option<&str>| {
        let found = events.iter().position(|e| e.kind == kind && e.unit.as_deref() == unit);
        found.ok_or_else(|| format!("no {kind} of {unit:?}: {events:#?}"))
    };
    let merged = at("merged", Some("U-1"))?;
    for added in events.iter().filter(|e| e.kind == "edit_unit_added") {
        assert!(at("run_started", added.unit.as_deref())? > merged, "{events:#?}");
    }
    let notices = events.iter().filter(|e| {
        let id = e.data.as_ref().and_then(|d| d["id"].as_str());
        e.kind == "inbox_item_added" && id.is_some_and(|id| id.starts_with("edit-notes-"))
    });
    assert_eq!(notices.count(), 1, "{events:#?}");
    Ok(())
}

#[test]
fn a_red_gate_whose_review_has_findings_adds_no_edit_unit() -> Result<(), Box<dyn std::error::Error>> {
    // Red for every commit of the unit and of any part of it.
    let red = PROJECT.replace(r#"run = "test -f a.txt""#, r#"run = "! ls U-1* >/dev/null 2>&1""#);
    let (_dir, mut core, options) = start("edit-red", &red)?;
    let mut driver = build_driver(&mut core, options)?;
    let reached = |core: &Core| count(core, "gate_result") >= 1 && count(core, "review_verdict") >= 1;
    let deadline = Instant::now() + Duration::from_secs(120);
    while !reached(&core) && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(reached(&core), "journal: {:#?}", core.events_after(0));
    for _ in 0..40 {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }

    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let data = |kind: &str| events.iter().find(|e| e.kind == kind).and_then(|e| e.data.clone());
    assert!(
        data("gate_result").is_some_and(|d| d["outcome"] == "red"),
        "{events:#?}"
    );
    let reviewed = data("review_answered").map(|d| d.to_string());
    assert!(reviewed.is_some_and(|text| text.contains("FINDING:")), "{events:#?}");
    for kind in ["edit_proposed", "edit_unit_added", "project_note", "merged"] {
        assert_eq!(count(&core, kind), 0, "{kind}: {events:#?}");
    }
    Ok(())
}
