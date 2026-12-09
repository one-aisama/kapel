//! End to end: a system check killed by a signal blocks the unit and returns the package to its previous version (R-096).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver, with_local_desk};
use kapel_core::core::Core;
use kapel_device::DeviceId;
use kapel_env::change::Actor;
use kapel_env::class::{Class, Element, ElementKind, Topic};
use kapel_env::package::{Package, Version};
use kapel_journal::Who;
use kapel_model::{Role, RunOutcome};
use kapel_system::{edit::Edit, record::Author, system::System};
use kapel_wire::device::device_event;
use kapel_wire::projectlife::switch_project_system;
use kapel_wire::systemword::{Asked, change_system, create_system};
use serde_json::json;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
gate = [{ name = "a", run = "test -f b.txt", timeout = 60 }]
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

/// Builds the temp project and the stand-in; a child writes the script, so this process never holds it open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" && printf '%s' "$4" > "$1/claude" && chmod +x "$1/claude" &&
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

#[test]
fn a_check_killed_by_a_signal_blocks_the_unit_and_returns_the_package() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-guard-crash-{}", std::process::id())));
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir.0).args([PROJECT, PLAN, CLAUDE]);
    assert!(sh.status()?.success());
    let config = "usage_assumed_percent = 10\n".to_owned();
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: config.clone(),
        claude: dir.0.join("claude").to_string_lossy().into_owned(),
    };
    let driver = build_driver(&mut core, options)?;
    let local = DeviceId::new("local").map_err(|e| e.to_string())?;
    let card = json!({
        "os": "linux", "os_version": "1", "memory_mib": 1u64 << 40, "cores": 1_000_000, "cpu_model": "m",
        "programs": {}, "env_version": "1", "projects": ["sample"], "kind": "own",
    });
    core.record(device_event("device_added", &local, card))?;
    core.record(device_event("device_confirmed", &local, json!({})))?;
    // The system holds a check that kills itself; one change makes version 2, the one the unit runs under.
    let who = |role| Who {
        role,
        session: Some("s7".into()),
        env: None,
        model: None,
    };
    let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
    let asked = Asked {
        project: "sample",
        actor: &Actor::Center,
        author: &author,
    };
    let check = Element {
        id: "crashing".into(),
        kind: ElementKind::Check,
        class: Class::Quality,
        topic: Topic::Other,
        enabled: true,
        text: "kill -9 $$".into(),
    };
    let web = System {
        name: "web".into(),
        logic: "build in steps".into(),
        steps: vec![],
        rules: vec![],
        utilities: vec![],
        hooks: vec![],
        watchers: vec![],
        counters: vec![],
        plan_template: "template".into(),
        package: Package {
            version: Version(1),
            elements: vec![check],
            docs: vec![],
        },
    };
    create_system(&mut core, asked, web).map_err(|e| format!("{e:?}"))?;
    change_system(&mut core, asked, "web", &Edit::SetLogic("worse".into()), "tweak").map_err(|e| format!("{e:?}"))?;
    switch_project_system(&mut core, "sample", who(Role::Owner), "web")?;
    let mut driver = with_local_desk(&mut core, driver, "sample", &config)?;
    let restored = |core: &Core| {
        core.events_after(0)
            .iter()
            .any(|r| r.event().kind == "package_restored")
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while !restored(&core) && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let kinds: Vec<_> = events.iter().map(|e| (e.kind.as_str(), &e.data)).collect();
    let data = |kind: &str| events.iter().find(|e| e.kind == kind).and_then(|e| e.data.clone());
    assert!(!events.iter().any(|e| e.kind == "merged"), "{kinds:#?}");
    // The gate result is already in the journal; a crashed check never lets it be green.
    let ended: Vec<_> = events
        .iter()
        .filter(|e| e.kind == "run_finished")
        .map(|e| e.outcome)
        .collect();
    assert!(
        !ended.is_empty() && !ended.contains(&Some(RunOutcome::Green)),
        "{kinds:#?}"
    );
    let crash = data("guard_crashed").ok_or("no guard crash")?;
    assert_eq!(crash["guard"], "crashing", "{kinds:#?}");
    // The restore is a new version (3) that holds the content of the previous one (1).
    let back = data("package_restored").ok_or("no package restored")?;
    let want = json!({"system": "web", "from": 2, "to": 3, "check": "crashing"});
    assert_eq!(back, want, "{kinds:#?}");
    let plan = kapel_wire::planrebuild::from_journal(core.events_after(0), "sample").ok_or("no plan")?;
    let item = plan
        .items
        .iter()
        .find(|i| i.id == "GUARD-1")
        .ok_or("no GUARD-1 in the plan")?;
    assert_eq!(item.parent, ["kapel:R-096"], "{kinds:#?}");
    Ok(())
}
