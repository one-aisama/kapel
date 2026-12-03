//! End to end: the serving driver removes the folders of merged and dropped units (R-015, R-077).
#![cfg(unix)]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use serde_json::json;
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
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "true", what = "w" }]
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

#[test]
fn turns_remove_and_journal_the_core_folders_of_merged_and_dropped_units() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-unit-cleanup-{}", std::process::id())));
    let (repo, units) = (dir.0.join("repo"), dir.0.join("units"));
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    assert!(Command::new("git").args(["init", "-q"]).arg(&repo).status()?.success());
    for unit in ["U-1", "U-2"] {
        std::fs::create_dir_all(units.join(unit))?;
        std::fs::create_dir_all(units.join(format!("review-{unit}-1")))?;
        std::fs::write(units.join(format!("{unit}.base")), "abc")?;
    }
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        // The usage is at its limit, so that no unit starts.
        config_text: "usage_assumed_percent = 100\n".into(),
        claude: "claude".into(),
    };
    let mut driver = build_driver(&mut core, options)?;
    for (unit, status) in [("U-1", "merged"), ("U-2", "dropped")] {
        let event = json!({"seq": 0, "kind": "status", "project": "sample", "who": {"role": "program"},
            "unit": unit, "data": {"status": status}});
        core.record(serde_json::from_value(event)?)?;
    }
    let removed = |core: &Core| {
        let events = core.events_after(0).iter().map(|r| r.event());
        let mut found: Vec<_> = events
            .filter(|e| e.kind == "unit_folders_removed")
            .map(|e| (e.unit.clone(), e.device.clone(), e.data.clone()))
            .collect();
        found.sort_by_key(|(unit, ..)| unit.clone());
        found
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while removed(&core).len() < 2 {
        assert!(Instant::now() < deadline, "not removed: {:?}", removed(&core));
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let expected = ["U-1", "U-2"].map(|unit| {
        let folders = json!({"folders": [unit, format!("review-{unit}-1"), format!("{unit}.base")]});
        (Some(unit.to_string()), Some("local".to_string()), Some(folders))
    });
    assert_eq!(removed(&core), expected);
    // Only the file of the environment check may be left in the units folder.
    for entry in std::fs::read_dir(units)? {
        assert_eq!(entry?.file_name(), ".environment.json");
    }
    Ok(())
}
