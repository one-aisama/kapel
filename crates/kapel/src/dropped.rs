//! The git branch and the sessions of a withdrawn unit are closed (R-047).

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::process::Command;

use kapel_core::core::Core;
use kapel_journal::{Recorded, State};
use kapel_model::UnitStatus;
use kapel_sessions::Registry;
use serde_json::json;

use crate::feed::write;
use crate::host::Host;
use crate::recover::program_event;

/// Deletes the branches the project has closed, and closes the live sessions of its dropped units.
pub(crate) fn close(core: &mut Core, repo: &Path, project: &str, host: &Host, stopped: &mut HashSet<String>) {
    delete_branches(core, repo, project);
    for number in sessions_of_dropped(core.events_after(0), project) {
        // A session marked stopped is not read as lost when it ends, and is closed only once.
        if stopped.insert(number.clone()) {
            host.close(&number);
        }
    }
}

/// Deletes the branch of every unit with a `branch_closed` that no `branch_deleted` followed, and records it.
fn delete_branches(core: &mut Core, repo: &Path, project: &str) {
    let mut due = BTreeSet::new();
    for event in core.events_after(0).iter().map(Recorded::event) {
        let Some(unit) = event.unit.as_ref().filter(|_| event.project == project) else {
            continue;
        };
        match event.kind.as_str() {
            "branch_closed" if plain(unit) => {
                due.insert(unit.clone());
            }
            "branch_deleted" => {
                due.remove(unit);
            }
            _ => {}
        }
    }
    for unit in due {
        match delete_branch(repo, &unit) {
            Ok(existed) => {
                let mut event = program_event(project, "branch_deleted", Some(&unit));
                event.data = Some(json!({"existed": existed}));
                write(core, event);
            }
            Err(error) => eprintln!("kapel serve: the branch of unit {unit} is not deleted: {error}"),
        }
    }
}

/// Whether the unit id may be part of a ref name given to git.
fn plain(unit: &str) -> bool {
    kapel_wire::unitclone::is_unit_name(unit)
}

/// Deletes `refs/heads/unit/<unit>`; tells whether it existed.
fn delete_branch(repo: &Path, unit: &str) -> Result<bool, String> {
    let name = format!("refs/heads/unit/{unit}");
    let git = |args: &[&str]| {
        let mut git = Command::new("git");
        git.arg("-C").arg(repo).args(args).arg(&name);
        git.output().map_err(|error| format!("cannot run git: {error}"))
    };
    let found = git(&["show-ref", "--verify", "--quiet"])?;
    // Exit code 1 says there is no such ref; any other failure says nothing about it.
    if found.status.code() == Some(1) {
        return Ok(false);
    }
    let done = if found.status.success() {
        git(&["update-ref", "--no-deref", "-d"])?
    } else {
        found
    };
    if done.status.success() {
        return Ok(true);
    }
    let stderr = String::from_utf8_lossy(&done.stderr);
    Err(format!("git failed: {}: {}", done.status, stderr.trim()))
}

/// The numbers of the sessions of the dropped units of the project that have not ended.
fn sessions_of_dropped(events: &[Recorded], project: &str) -> Vec<String> {
    let state = State::from_events(events);
    let registry = Registry::from_events(events);
    (events.iter().map(Recorded::event))
        .filter(|e| e.kind == "session_created" && e.project == project)
        .filter(|e| {
            let status = e.unit.as_deref().and_then(|unit| state.status_in(project, unit));
            status == Some(UnitStatus::Dropped)
        })
        .filter_map(|e| registry.get(e.data.as_ref()?.get("number")?.as_str()?))
        .filter(|entry| entry.project == project && !entry.state.is_some_and(|s| s.is_terminal()))
        .map(|entry| entry.record.number.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use serde_json::Value;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn git(repo: &Path, args: &[&str]) -> R<bool> {
        let mut git = Command::new("git");
        git.args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
        Ok(git.arg("-C").arg(repo).args(args).output()?.status.success())
    }

    /// A repository with the branch of U-1, and a journal where `project` has closed the branch of `unit`.
    fn setup(name: &str, project: &str, unit: &str) -> R<(TestDir, Core)> {
        let dir = TestDir::new("kapel-dropped", name)?;
        assert!(git(&dir, &["init", "-q", "-b", "main"])?);
        assert!(git(
            &dir,
            &["commit", "-q", "--allow-empty", "--no-gpg-sign", "-m", "c"]
        )?);
        assert!(git(&dir, &["branch", "unit/U-1"])?);
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        core.record(program_event(project, "branch_closed", Some(unit)))?;
        Ok((dir, core))
    }

    #[test]
    fn plain_agrees_with_the_shared_unit_name_check() {
        for unit in ["U-1", "fix-0.5.0-1", "", "-x", "a..b", ".x", "x.lock", "x.", "a/b"] {
            assert_eq!(plain(unit), kapel_wire::unitclone::is_unit_name(unit), "{unit:?}");
        }
        assert!(plain("fix-0.5.0-1") && !plain("a..b"));
    }

    fn has_branch(repo: &Path) -> R<bool> {
        git(repo, &["show-ref", "--verify", "--quiet", "refs/heads/unit/U-1"])
    }

    fn deleted(core: &Core) -> Vec<Option<Value>> {
        let events = core.events_after(0).iter().map(Recorded::event);
        let own = events.filter(|e| e.kind == "branch_deleted");
        own.map(|e| e.data.clone()).collect()
    }

    #[test]
    fn the_branch_is_gone_after_one_call_and_a_second_call_does_nothing() -> R {
        let (dir, mut core) = setup("gone", "demo", "U-1")?;
        delete_branches(&mut core, &dir, "demo");
        assert!(!has_branch(&dir)?);
        assert_eq!(deleted(&core), [Some(json!({"existed": true}))]);
        let recorded = core.events_after(0).len();
        delete_branches(&mut core, &dir, "demo");
        assert_eq!(core.events_after(0).len(), recorded);
        Ok(())
    }

    #[test]
    fn a_unit_without_a_branch_ref_is_recorded_once() -> R {
        let (dir, mut core) = setup("none", "demo", "U-2")?;
        delete_branches(&mut core, &dir, "demo");
        delete_branches(&mut core, &dir, "demo");
        assert_eq!(deleted(&core), [Some(json!({"existed": false}))]);
        assert!(has_branch(&dir)?);
        Ok(())
    }

    #[test]
    fn an_event_of_another_project_is_ignored() -> R {
        let (dir, mut core) = setup("other", "beta", "U-1")?;
        delete_branches(&mut core, &dir, "demo");
        assert!(has_branch(&dir)?);
        assert!(deleted(&core).is_empty());
        Ok(())
    }
}
