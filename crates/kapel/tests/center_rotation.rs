//! A served project moves its central session to the next connection when the limit of the first one runs out (R-141).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_journal::Event;
use kapel_metrics::settings::Settings;
use kapel_sessions::SessionState;
use kapel_system::connection::{Connection, added_event};
use kapel_wire::centerhandover::{HANDOVER, center_links};
use kapel_wire::session::registry_of;
use kapel_wire::settingslog::change_setting;
use serde_json::{Value, json};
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
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
roles.center = { model = "c1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The role comes from the --model argument. An executor session ends without a commit, so the unit
/// waits for the center. The first center session reports its limit reached and its turn stays open;
/// a later one stays silent.
const CLAUDE: &str = r#"#!/bin/sh
model="$*"
init='{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$model" in
        *c1*)
            mkdir "$0.limited" 2>/dev/null || continue
            printf '%s\n' "$init"
            printf '%s\n' '{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","rateLimitType":"five_hour"}}' ;;
        *)
            printf '%s\n' "$init"
            printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"nothing yet"}' ;;
    esac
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
fn a_limited_center_session_is_followed_by_one_on_the_next_connection() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-center-rotation-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    let commit = "git init -q -b main && git add -A && \
        git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start";
    let mut git = Command::new("sh");
    git.args(["-c", commit]).current_dir(&repo);
    assert!(git.status()?.success());
    let claude = dir.0.join("claude");
    // A child writes the script: no handle of this process can keep it busy when it is run.
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut sh = Command::new("sh");
    sh.args(["-c", write, "sh", CLAUDE]).arg(&claude);
    assert!(sh.status()?.success());

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    for (name, login) in [("main", "work"), ("spare", "other")] {
        core.record(added_event(&Connection {
            name: name.into(),
            harness: "claude_code".into(),
            login: login.into(),
            device: "local".into(),
        }))?;
    }
    let listing: Event = serde_json::from_value(json!({
        "seq": 0, "kind": "project_connections_set", "project": "sample", "who": {"role": "owner"},
        "data": {"connections": ["main", "spare"], "primary": "main"},
    }))?;
    core.record(listing)?;
    // No sub-centers: with them a standing main center holds the turn and the desk calls none.
    let mut settings = Settings::default();
    change_setting(
        &mut core,
        &mut settings,
        "sample",
        "max_subcenters",
        0,
        "owner",
        "test",
        0,
    )?;

    let linked = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == HANDOVER);
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut turns = Vec::new();
    while !linked(&core) && Instant::now() < deadline {
        let results = format!("{:?}", driver.turn(&mut core));
        if results != "[]" {
            turns.push(results);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<&Event> = core.events_after(0).iter().map(|r| r.event()).collect();
    assert!(linked(&core), "journal: {events:#?}\nturns: {turns:#?}");

    // The sessions of the center desk: sub-centers have the role "center" too (R-016).
    let centers: Vec<(&str, &Value)> = events
        .iter()
        .filter(|e| e.kind == "session_created")
        .filter_map(|e| Some((e.who.session.as_deref()?, &e.data.as_ref()?["connection"])))
        .filter(|(number, _)| number.starts_with("center-"))
        .collect();
    let [(first, on_first), (second, on_second)] = centers[..] else {
        return Err(format!("not two center sessions: {centers:?}").into());
    };
    assert_eq!((on_first, on_second), (&json!("main"), &json!("spare")));
    let links = center_links(core.events_after(0), "sample");
    assert_eq!(links, [(first.to_string(), second.to_string())]);
    let registry = registry_of(&core);
    let state = |number: &str| registry.get(number).and_then(|e| e.state);
    assert_eq!(state(first), Some(SessionState::Dropped));
    assert!(state(second).is_none_or(|s| !s.is_terminal()));
    Ok(())
}
