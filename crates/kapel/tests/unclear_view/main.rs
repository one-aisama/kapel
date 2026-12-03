//! The live unclear view test: an unclear unit becomes a question for the owner (R-019, R-022).
#![cfg(unix)]

mod project;

use kapel::projectfiles::load_project;
use std::process::Command;

#[test]
fn the_sample_project_loads_and_has_its_first_commit() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("kapel-unclear-view-{}", std::process::id()));
    let (repo, claude) = project::write(&dir)?;
    let loaded = load_project(&repo);
    let log = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["log", "--format=%s", "main"])
        .output();
    let script_written = claude.is_file();
    std::fs::remove_dir_all(&dir)?;

    let loaded = loaded?;
    assert_eq!(loaded.file.name, "sample");
    let units: Vec<_> = loaded.plan.units.iter().map(|u| u.id.as_str()).collect();
    assert_eq!(units, ["U-1", "U-2"]);
    assert_eq!(String::from_utf8(log?.stdout)?, "start\n");
    assert!(script_written);
    Ok(())
}
