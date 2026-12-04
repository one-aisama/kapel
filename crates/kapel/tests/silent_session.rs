//! `kapel serve` breaks off a session that went silent past the threshold and gives its unit back (R-101).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_journal::state::STATUS_KIND;
use kapel_metrics::settings::Settings;
use kapel_wire::settingslog::change_setting;
use kapel_wire::silence::last_movement;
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
gate = [{ name = "a", run = "true", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "true", what = "w" }]
"#;

/// Builds the temp project and a claude that prints init on its first message and then nothing. A child
/// writes the script, so this process never holds it open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" &&
printf '%s\n' '#!/bin/sh' 'read -r line' \
    "echo '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s\",\"model\":\"m1\",\"capabilities\":[]}'" \
    'while read -r line; do :; done' > "$1/claude" && chmod +x "$1/claude" &&
cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Where the unit is first given back to the loop as stuck.
fn stuck(events: &[Recorded]) -> Option<usize> {
    events.iter().map(Recorded::event).position(|e| {
        let data = e.data.as_ref();
        e.kind == STATUS_KIND && e.unit.as_deref() == Some("U-1") && data.is_some_and(|d| d["status"] == "stuck")
    })
}

#[test]
fn a_silent_session_is_broken_off_and_its_unit_is_given_back() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-silent-session-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir.0).args([PROJECT, PLAN]);
    assert!(sh.status()?.success());

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let mut settings = Settings::default();
    let name = "session_silent_secs";
    change_setting(&mut core, &mut settings, "sample", name, 1, "owner", "test", 1)?;
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: "usage_assumed_percent = 10".into(),
        claude: dir.0.join("claude").to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    while stuck(core.events_after(0)).is_none() && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }

    let events = core.events_after(0);
    let kinds: Vec<_> = events.iter().map(|r| (&r.event().kind, &r.event().data)).collect();
    let given_back = stuck(events).ok_or_else(|| format!("the unit is not given back: {kinds:#?}"))?;
    // The sub-center of the run is silent too: only the events of the unit's session count.
    let find = |kind: &str| {
        let found = (events.iter().enumerate())
            .find(|(_, r)| r.event().kind == kind && r.event().unit.as_deref() == Some("U-1"));
        found.ok_or_else(|| format!("no {kind} of U-1 in the journal: {kinds:#?}"))
    };
    let (broke_at, broke) = find("session_broke_off")?;
    let (dropped_at, dropped) = find("session_dropped")?;
    assert!(broke_at < dropped_at && dropped_at < given_back, "{kinds:#?}");
    let session = broke.event().data.as_ref().and_then(|d| d["session"].as_str());
    assert!(session.is_some());
    assert_eq!(dropped.event().who.session.as_deref(), session);
    assert!(last_movement(events, "sample", "U-1") >= Some(broke.at_ms()));
    Ok(())
}
