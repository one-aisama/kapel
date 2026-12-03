//! A device whose card is not confirmed by the check on it gets no unit from `kapel serve` (R-062).
#![cfg(target_os = "linux")]

use kapel::devbeat::LocalAlive;
use kapel::devdesk::DeviceDesk;
use kapel::devjournal::record_local_check;
use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_device::{ClaudePin, DeviceCard, DeviceId, Kind, Os, Probed, Processor, Verdict, confirm};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

type R = Result<(), Box<dyn std::error::Error>>;

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "2"
gate = [{ name = "a", run = "test -f a.txt", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [
    { id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" },
]
"#;

/// A stand-in claude that answers every prompt and does no work.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"ok"}'
done
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// The sample project in a git repository and the stand-in claude, in the temp folder.
fn sample(dir: &Dir) -> R {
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
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "start"],
    ] {
        let git = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgsign=false",
        ];
        let mut command = Command::new("git");
        assert!(command.arg("-C").arg(&repo).args(git).args(args).status()?.success());
    }
    // A child writes the script, so that no writer of it is open in this process when it is run.
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut command = Command::new("sh");
    command.args(["-c", write, "sh", CLAUDE]).arg(dir.0.join("claude"));
    assert!(command.status()?.success());
    Ok(())
}

/// Records the check of the local card that states `stated` MiB on a device that has 8000 MiB.
fn check_card(core: &mut Core, stated: u64) -> R {
    let card = DeviceCard {
        id: DeviceId::new("local").map_err(|e| e.to_string())?,
        os: Os::Linux,
        os_version: "1".into(),
        memory_mib: stated,
        processor: Processor {
            cores: 4,
            model: "m".into(),
        },
        programs: BTreeMap::new(),
        env_version: "2".into(),
        projects: vec!["sample".into()],
        kind: Kind::Own,
    };
    let probed = Probed {
        os: Os::Linux,
        os_version: "1".into(),
        memory_mib: 8000,
        cores: 4,
        cpu_model: "m".into(),
        programs: BTreeMap::new(),
        claude_version: Some("1".into()),
    };
    let verdict: Verdict = confirm(&card, &probed, &ClaudePin("1".into()));
    record_local_check(core, &card, &verdict)?;
    Ok(())
}

#[test]
fn an_overstated_card_gets_no_unit_until_a_correct_one_is_confirmed() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-device-confirm-{}", std::process::id())));
    sample(&dir)?;
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: dir.0.join("repo"),
        config_text: "usage_assumed_percent = 10".into(),
        claude: dir.0.join("claude").to_string_lossy().into_owned(),
    };
    let driver = build_driver(&mut core, options)?;
    check_card(&mut core, 16000)?;
    let desk = DeviceDesk::open(&mut core, "sample", Box::new(LocalAlive))?;
    let mut driver = driver.with_desk(desk.sessions_on("local"));
    for _ in 0..4 {
        let turn = format!("{:?}", driver.turn(&mut core));
        assert!(!turn.contains("Started { unit"), "{turn}");
    }
    let events = core.events_after(0).iter().map(|r| r.event());
    let rejected: Vec<_> = events.filter(|e| e.kind == "device_rejected").collect();
    let [event] = rejected.as_slice() else {
        return Err(format!("{rejected:?}").into());
    };
    assert_eq!(event.device.as_deref(), Some("local"));
    assert_eq!(event.data.as_ref().ok_or("no data")?["reason"], "memory_overstated");

    check_card(&mut core, 8000)?;
    let turn = format!("{:?}", driver.turn(&mut core));
    assert!(turn.contains(r#"Started { unit: "U-1""#), "{turn}");
    Ok(())
}
