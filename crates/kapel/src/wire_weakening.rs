//! The logic of the separate review of weakened tests of a commit (R-054), not yet hooked into the reviews.

use kapel_core::core::Core;
use kapel_gate::mark::Fingerprint;
use kapel_journal::Recorded;
use kapel_wire::codegate::{find_weakenings, record_weakening_review, weakening_reviewed};
use kapel_wire::reviewfacts::unit_verdict;
use kapel_wire::unitdiff::read_unit_change;
use std::path::Path;

/// One text line per weakened test of the unit's change; empty when none or when the diff cannot be read.
pub fn weakening_lines(repo: &Path, base: &str, commit: &str) -> Vec<String> {
    let Ok(change) = read_unit_change(repo, base, commit) else {
        return Vec::new();
    };
    find_weakenings(&change)
        .tests
        .iter()
        .map(|weakening| format!("{weakening:?}"))
        .collect()
}

/// True when the journal holds an accepted weakening review of this unit and tip.
pub fn already_reviewed(events: &[Recorded], project: &str, unit: &str, commit: &str, env_version: &str) -> bool {
    weakening_reviewed(events, project, unit, &Fingerprint::of(commit, env_version))
}

/// The session number of the second reviewer of this unit and commit, from its start event.
pub fn second_reviewer(events: &[Recorded], project: &str, unit: &str, commit: &str) -> Option<String> {
    let mut started = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "weakening_review_started" && e.project == project && e.unit.as_deref() == Some(unit));
    let data = started.rfind(|e| e.commit.as_deref() == Some(commit))?.data.as_ref();
    Some(data?.get("session")?.as_str()?.to_owned())
}

/// Turns the second reviewer's answer into a gate verdict and records it; true when it accepted the tip.
pub fn record_answer(
    core: &mut Core,
    project: &str,
    (unit, commit, env_version): (&str, &str, &str),
    session: &str,
    (passed, reasons): (bool, &str),
) -> Result<bool, String> {
    let verdict = unit_verdict(
        core.events_after(0),
        project,
        unit,
        commit,
        env_version,
        session,
        passed,
        reasons,
    )
    .map_err(|error| error.to_string())?;
    let tip = Fingerprint::of(commit, env_version);
    record_weakening_review(core, project, unit, &verdict, &tip).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::error::Error;
    use std::process::Command;

    type R = Result<(), Box<dyn Error>>;

    fn git(dir: &Path, args: &[&str]) -> Result<String, Box<dyn Error>> {
        let out = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t"])
            .args(args)
            .output()?;
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    }

    /// A repository whose unit commit deletes the only test; gives the folder, the base and the commit.
    fn repo(label: &str) -> Result<(std::path::PathBuf, String, String), Box<dyn Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-weaklogic-{}-{label}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        git(&dir, &["init", "-q"])?;
        std::fs::write(dir.join("a.rs"), "#[test]\nfn a() {\n    assert!(x);\n}\n")?;
        git(&dir, &["add", "-A"])?;
        git(&dir, &["commit", "-qm", "base"])?;
        let base = git(&dir, &["rev-parse", "HEAD"])?;
        std::fs::write(dir.join("a.rs"), "fn b() {}\n")?;
        git(&dir, &["commit", "-qam", "unit"])?;
        Ok((dir.clone(), base, git(&dir, &["rev-parse", "HEAD"])?))
    }

    fn write(core: &mut Core, kind: &str, commit: Option<&str>, data: Value) -> R {
        let event = json!({"seq": 0, "kind": kind, "project": "p", "unit": "U-1", "commit": commit, "who": {"role": "reviewer"}, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    #[test]
    fn a_deleted_test_gives_one_line_and_a_bad_diff_gives_none() -> R {
        let (dir, base, commit) = repo("lines")?;
        assert_eq!(weakening_lines(&dir, &base, &commit).len(), 1);
        assert!(weakening_lines(&dir, "nope", &commit).is_empty());
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn the_second_reviewer_is_read_from_its_start_event() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-weaklogic-{}-start", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        assert_eq!(second_reviewer(core.events_after(0), "p", "U-1", "c1"), None);
        write(
            &mut core,
            "weakening_review_started",
            Some("c1"),
            json!({"session": "3"}),
        )?;
        assert_eq!(
            second_reviewer(core.events_after(0), "p", "U-1", "c1").as_deref(),
            Some("3")
        );
        assert_eq!(second_reviewer(core.events_after(0), "p", "U-1", "c2"), None);
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn an_answer_is_recorded_once_and_then_the_tip_counts_as_reviewed() -> R {
        let (dir, _, commit) = repo("answer")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"unit": "U-1", "commit": commit, "session": "1"});
        write(&mut core, "result_handed_in", None, data)?;
        write(
            &mut core,
            "session_created",
            None,
            json!({"number": "3", "role": "reviewer"}),
        )?;
        assert!(!already_reviewed(core.events_after(0), "p", "U-1", &commit, "e"));
        let key = ("U-1", commit.as_str(), "e");
        assert!(record_answer(&mut core, "p", key, "3", (true, "fine"))?);
        assert!(already_reviewed(core.events_after(0), "p", "U-1", &commit, "e"));
        assert!(record_answer(&mut core, "p", key, "9", (true, "fine")).is_err());
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
