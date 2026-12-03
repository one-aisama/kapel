//! The live unclear view test: an unclear unit becomes a question for the owner (R-019, R-022).
#![cfg(target_os = "linux")]

mod project;
mod served;

use kapel::projectfiles::load_project;
use kapel_core::core::Core;
use kapel_link::{Action, Link, Reply};
use kapel_wire::word::words_from_events;
use kapel_word::WordKind;
use serde_json::Value;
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
fn the_question_is_listed_and_the_answer_reaches_the_center() -> Result<(), Box<dyn std::error::Error>> {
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

    let answer = Action::Answer {
        notification: asked[0].id.clone(),
        reply: Reply::Choice {
            index: 1,
            text: "blue".into(),
        },
    };
    let done = link.act(&answer);
    assert!(done.is_ok(), "{done:?}");
    let second = served.dir.join("claude.second");
    wait_for("the second call of the center", || match second.exists() {
        true => Ok(()),
        false => Err("no task with the answer".into()),
    })?;
    let message: Value = serde_json::from_str(&std::fs::read_to_string(&second)?)?;
    let task = message["message"]["content"].as_str().ok_or("no task text")?;
    assert!(task.contains("Case: answered\nUnit U-1:"), "{task}");
    let told = task.lines().find(|line| line.starts_with("inbox_item_answered "));
    let told = told.ok_or("no answer in the task")?;
    for part in [r#""choice":1"#, r#""text":"blue""#, r#""unit_to_release":"U-1""#] {
        assert!(told.contains(part), "{told}");
    }

    // The stop removes the folder of the server; a second name keeps the journal readable after it.
    let kept = served.dir.with_extension("journal");
    std::fs::hard_link(served.dir.join("j.jsonl"), &kept)?;
    drop(served);
    let core = Core::open(&kept);
    std::fs::remove_file(&kept)?;
    let core = core?;
    let words = words_from_events(core.events_after(0));
    let words: Vec<_> = words.iter().map(|w| (w.kind, w.text.as_str())).collect();
    assert_eq!(words, [(WordKind::View, "blue")]);
    let events = core.events_after(0).iter().map(|r| r.event());
    let calls = events.filter(|e| e.kind == "center_called" && e.unit.as_deref() == Some("U-1"));
    let cases: Vec<_> = calls.filter_map(|e| Some(e.data.as_ref()?["case"].clone())).collect();
    assert_eq!(cases, ["unclear", "answered"]);
    Ok(())
}
