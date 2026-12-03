//! The live unclear view test: an unclear unit becomes a question for the owner (R-019, R-022).
#![cfg(target_os = "linux")]

mod project;
mod served;

use kapel::projectfiles::load_project;
use served::{questions, serve, units_in, wait_for};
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

#[test]
fn the_question_is_listed_while_the_unit_waits() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("kapel-unclear-live-{}", std::process::id()));
    let (served, mut link) = serve(dir)?;
    let mut asked = Vec::new();
    wait_for("the question", || {
        asked = questions(&mut link)?;
        match asked.as_slice() {
            [] => Err("no question".into()),
            _ => Ok(()),
        }
    })?;
    assert_eq!(asked.len(), 1, "{asked:?}");
    let question = &asked[0];
    assert_eq!(question.title, "which colour?");
    assert_eq!(question.options, ["red", "blue"]);
    assert_eq!(question.recommended, Some(0));
    assert_eq!(units_in(&mut link, "waits_answer")?, 1);
    assert_eq!(units_in(&mut link, "done")?, 0);

    // The second unit hands in only now, while the question is open.
    std::fs::write(served.dir.join("claude.go"), "")?;
    wait_for("the second unit", || match units_in(&mut link, "done")? {
        1 => Ok(()),
        done => Err(format!("{done} units done")),
    })?;
    assert_eq!(questions(&mut link)?, asked);
    assert_eq!(units_in(&mut link, "waits_answer")?, 1);
    Ok(())
}
