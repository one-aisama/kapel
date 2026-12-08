//! The revert of a guilty merge, made and checked in a fresh clone (R-079, R-041).

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::mergejob::{Checked, MergeAsk, Ran, Settled, check};
use crate::remoteclone::RemoteRepo;
use kapel_core::core::Core;
use kapel_journal::{Event, State};
use kapel_merge::queue::{Check, Entry, Queue};
use kapel_model::{Role, RunOutcome, UnitStatus};
use kapel_plan::MoveProof;
use kapel_runs::local::{Limiter, Step};
use kapel_wire::fullrun::fold;
use kapel_wire::mergerun::{MergeRunError, admit_and_move};
use kapel_wire::status::record_move_in;
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut git = Command::new("git");
    git.arg("-C")
        .arg(dir)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false"]);
    git.args(["-c", "user.name=Kapel", "-c", "user.email=kapel@localhost"]);
    let output = git.args(args).output().map_err(|error| error.to_string())?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    if output.status.success() {
        return Ok(text(&output.stdout));
    }
    Err(format!("git {args:?} failed: {}", text(&output.stderr)))
}

/// Reverts the merge commit `guilty` in a fresh clone of the main tip, fetches the branch
/// `unit/<unit>-rollback` into the repository and checks its merge with `steps`, on the device
/// `place` when there is one (R-064). A conflict or a red gate is an error result; a gate with no
/// result is kept as such for [`gave_no_result`], and [`settle_rollback`] never passes it.
pub fn spawn_rollback(
    mut ask: MergeAsk,
    unit: &str,
    guilty: &str,
    steps: Vec<Step>,
    limiter: Limiter,
    place: Option<Arc<RemoteRepo>>,
) -> JoinHandle<Ran> {
    let (unit, guilty) = (unit.to_owned(), guilty.to_owned());
    std::thread::spawn(move || {
        let branch = format!("unit/{unit}-rollback");
        let mut clone = ask.folder.clone().into_os_string();
        clone.push("-clone");
        let clone = Path::new(&clone);
        let revert = || -> Result<String, String> {
            let (source, target) = (ask.repo.to_string_lossy(), clone.to_string_lossy());
            git(&ask.repo, &["clone", "-q", "-b", &ask.main_branch, &source, &target])?;
            git(clone, &["checkout", "-q", "-b", &branch])?;
            git(clone, &["revert", "--no-edit", "-m", "1", &guilty])?;
            let change = git(clone, &["rev-parse", "HEAD"])?;
            let refspec = format!("{branch}:refs/heads/{branch}");
            git(&ask.repo, &["fetch", "-q", "-f", &target, &refspec])?;
            Ok(change)
        };
        let reverted = revert();
        drop(std::fs::remove_dir_all(clone));
        ask.unit = format!("{unit}-rollback");
        let result = reverted.and_then(|change| {
            ask.change = change;
            match check(&ask, &steps, &limiter, place.as_ref()).map_err(|error| error.to_string())? {
                Checked::Conflict { .. } => Err("the revert conflicts with main".to_owned()),
                Checked::Merged { gate, .. } if gate.outcome() == RunOutcome::Red => {
                    Err("the merge gate is red".to_owned())
                }
                merged => Ok(merged),
            }
        });
        Ran { ask, result }
    })
}

/// Whether the gate of the checked revert gave no result: only such a rollback runs again (R-064).
pub(crate) fn gave_no_result(ran: &Ran) -> bool {
    matches!(&ran.result, Ok(Checked::Merged { gate, .. }) if gate.outcome() == RunOutcome::NoResult)
}

/// Moves main to the green merge of the revert through the journal gate.
fn move_main(core: &mut Core, ask: &MergeAsk, result: Result<Checked, String>) -> Result<(), Settled> {
    let Checked::Merged {
        old, new, tree, gate, ..
    } = result.map_err(Settled::Held)?
    else {
        return Err(Settled::Held("the revert conflicts with main".to_owned()));
    };
    if gate.outcome() != RunOutcome::Green {
        return Err(Settled::Held("the merge gate is red or gave no result".to_owned()));
    }
    let mut queue = Queue::new(&old);
    let entry = Entry {
        unit: ask.unit.clone(),
        change: ask.change.clone(),
    };
    queue.push(entry).map_err(|error| Settled::Held(format!("{error:?}")))?;
    let check = Check {
        base: old,
        stack: vec![ask.change.clone()],
    };
    let (repo, main) = (&ask.repo, &ask.main_branch);
    match admit_and_move(core, &ask.project, &mut queue, &check, &tree, repo, main, &new) {
        Ok(_) => Ok(()),
        Err(MergeRunError::MainMoved) => Err(Settled::Retry("the main branch moved".to_owned())),
        Err(MergeRunError::JournalFault(why)) => Err(Settled::Retry(why)),
        Err(ref error @ MergeRunError::DirtyMain(ref files)) => Err(Settled::Dirty(error.to_string(), files.clone())),
        Err(error) => Err(Settled::Held(error.to_string())),
    }
}

/// Records the program event `kind` of `unit`; a failed write is only printed.
fn note(core: &mut Core, project: &str, unit: &str, kind: &str, data: Value) {
    let who = json!({"role": "program"});
    let event = json!({"seq": 0, "kind": kind, "project": project, "who": who, "unit": unit, "data": data});
    let recorded = serde_json::from_value::<Event>(event).map_err(|error| error.to_string());
    if let Err(error) = recorded.and_then(|event| core.record(event).map(drop).map_err(|e| e.to_string())) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

/// Whether `unit` is a fix of the project: the `fix` of a `fix_unit_needed`, or a unit made from it.
fn is_fix(core: &Core, project: &str, unit: &str) -> bool {
    core.events_after(0).iter().map(|r| r.event()).any(|e| {
        let fix = e.data.as_ref().and_then(|d| d["fix"].as_str());
        let named = |fix: &str| unit == fix || unit.starts_with(&format!("{fix}-"));
        e.kind == "fix_unit_needed" && e.project == project && fix.is_some_and(named)
    })
}

/// Settles a checked revert of `unit` on the thread of the core: only a green gate moves main; the
/// unit then leaves Merged or Done for RolledBack and the center is told to plan the fix. A failure,
/// a moved main or a faulted journal records `rollback_failed` and leaves main and the status.
/// A dirty checkout of main records nothing: the caller tries again once it is clean (R-041).
pub fn settle_rollback(core: &mut Core, ran: Ran, unit: &str) -> Settled {
    let Ran { ask, result } = ran;
    let project = ask.project.as_str();
    let was_done = State::from_events(core.events_after(0)).status_in(project, unit) == Some(UnitStatus::Done);
    let failed = match move_main(core, &ask, result) {
        Ok(()) => {
            let proof = MoveProof {
                merged: true,
                full_run_green: false,
            };
            match record_move_in(core, project, unit, UnitStatus::RolledBack, Role::Program, &proof) {
                Ok(_) => {
                    let red = fold(core, project)
                        .open_red
                        .and_then(|red| red.data?.get("number").cloned());
                    note(
                        core,
                        project,
                        unit,
                        "unit_rolled_back",
                        json!({"revert": ask.change, "snapshot": red}),
                    );
                    // A revert of a fix goes to the center: no fix of a fix is planned (R-079).
                    if !is_fix(core, project, unit) {
                        let needed = json!({"fix": format!("{unit}-fix"), "was_done": was_done});
                        note(core, project, unit, "fix_unit_needed", needed);
                    }
                    return Settled::Signals(Vec::new());
                }
                Err(error) => Settled::Held(format!("{error:?}")),
            }
        }
        Err(settled) => settled,
    };
    let (Settled::Held(reason) | Settled::Retry(reason)) = &failed else {
        return failed;
    };
    note(core, project, unit, "rollback_failed", json!({"reason": reason}));
    failed
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::mergejob::tests::Temp;
    use kapel_journal::state::STATUS_KIND;
    use std::error::Error;

    /// Merges `U-1` into main, optionally edits its file on main, then reverts the merge with the gate step `test`.
    fn rollback(label: &str, edit: bool, test: &str) -> Result<Ran, Box<dyn Error>> {
        let temp = Temp::forked(label, "unit.rs")?;
        temp.git(&["merge", "--no-ff", "-q", "-m", "Merge U-1", "unit/U-1"])?;
        let guilty = temp.git(&["rev-parse", "main"])?;
        if edit {
            std::fs::write(temp.0.join("repo/unit.rs"), "edited")?;
            temp.git(&["commit", "-q", "-am", "edit"])?;
        }
        rollback_of(&temp, &guilty, test)
    }

    /// Reverts the merge commit `guilty` of `U-1` in `temp` with the gate step `test`.
    fn rollback_of(temp: &Temp, guilty: &str, test: &str) -> Result<Ran, Box<dyn Error>> {
        let ask = MergeAsk {
            project: "demo".to_owned(),
            repo: temp.0.join("repo"),
            folder: temp.0.join("merge"),
            main_branch: "main".to_owned(),
            env_version: "1".to_owned(),
            unit: String::new(),
            change: guilty.to_owned(),
            code_map: None,
            base: None,
            prepared: Default::default(),
            suites: Default::default(),
            trailers: None,
            from_journal: Default::default(),
        };
        let step = Step {
            name: "gone".to_owned(),
            run: test.to_owned(),
            heavy: false,
            timeout_secs: 30,
        };
        let ran = spawn_rollback(ask, "U-1", guilty, vec![step], Limiter::default(), None).join();
        ran.map_err(|_| "the thread panicked".into())
    }

    #[test]
    fn a_green_revert_gives_a_checked_result() -> Result<(), Box<dyn Error>> {
        let ran = rollback("rb-green", false, "test ! -f unit.rs")?;
        assert!(matches!(ran.result, Ok(Checked::Merged { .. })));
        assert_eq!(ran.ask.unit, "U-1-rollback");
        Ok(())
    }

    #[test]
    fn a_red_revert_and_a_conflict_give_errors() -> Result<(), Box<dyn Error>> {
        assert!(rollback("rb-red", false, "test -f unit.rs")?.result.is_err());
        assert!(rollback("rb-conflict", true, "true")?.result.is_err());
        Ok(())
    }

    /// Merges `U-1` into main, marks it `status`, reverts it with the gate step `test` and settles it;
    /// returns the main commit before, the temp folder, the core and what the settle said.
    fn settled(
        label: &str,
        status: UnitStatus,
        test: &str,
        fault: bool,
    ) -> Result<(String, Temp, Core, Settled), Box<dyn Error>> {
        let temp = Temp::forked(label, "unit.rs")?;
        temp.git(&["merge", "--no-ff", "-q", "-m", "Merge U-1", "unit/U-1"])?;
        let main = temp.git(&["rev-parse", "main"])?;
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let who = json!({"role": "program"});
        let data = json!({"status": status});
        let event = json!({"seq": 0, "kind": STATUS_KIND, "project": "demo", "who": who, "unit": "U-1", "data": data});
        core.record(serde_json::from_value(event)?)?;
        let ran = rollback_of(&temp, &main, test)?;
        if fault {
            core.fail_journal_for_tests("disk full");
        }
        let settled = settle_rollback(&mut core, ran, "U-1");
        Ok((main, temp, core, settled))
    }

    fn kinds(core: &Core) -> Vec<String> {
        core.events_after(0).iter().map(|r| r.event().kind.clone()).collect()
    }

    #[test]
    fn a_green_revert_moves_main_and_rolls_the_unit_back_from_merged_and_from_done() -> Result<(), Box<dyn Error>> {
        for (status, name) in [(UnitStatus::Merged, "merged"), (UnitStatus::Done, "done")] {
            let (main, temp, core, settled) = settled(name, status, "test ! -f unit.rs", false)?;
            assert!(matches!(settled, Settled::Signals(_)));
            assert_ne!(temp.git(&["rev-parse", "main"])?, main);
            let state = State::from_events(core.events_after(0));
            assert_eq!(state.status_in("demo", "U-1"), Some(UnitStatus::RolledBack));
            assert!(kinds(&core).ends_with(&["unit_rolled_back".to_owned(), "fix_unit_needed".to_owned()]));
        }
        Ok(())
    }

    #[test]
    fn a_revert_of_a_fix_plans_no_fix_of_the_fix() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("rb-fix", "unit.rs")?;
        temp.git(&["merge", "--no-ff", "-q", "-m", "Merge U-1", "unit/U-1"])?;
        let main = temp.git(&["rev-parse", "main"])?;
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let merged = json!({"status": UnitStatus::Merged});
        note(&mut core, "demo", "U-1", STATUS_KIND, merged);
        note(&mut core, "demo", "U-0", "fix_unit_needed", json!({"fix": "U-1"}));
        let ran = rollback_of(&temp, &main, "test ! -f unit.rs")?;
        assert!(matches!(settle_rollback(&mut core, ran, "U-1"), Settled::Signals(_)));
        let after_first = kinds(&core).iter().filter(|k| *k == "fix_unit_needed").count();
        assert_eq!(
            (after_first, kinds(&core).last().map(String::as_str)),
            (1, Some("unit_rolled_back"))
        );
        assert!(is_fix(&core, "demo", "U-1-fix") && !is_fix(&core, "demo", "U-2"));
        Ok(())
    }

    #[test]
    fn unit_rolled_back_holds_the_snapshot_number_of_an_open_red() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("rb-snapshot", "unit.rs")?;
        temp.git(&["merge", "--no-ff", "-q", "-m", "Merge U-1", "unit/U-1"])?;
        let main = temp.git(&["rev-parse", "main"])?;
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        note(
            &mut core,
            "demo",
            "U-1",
            STATUS_KIND,
            json!({"status": UnitStatus::Merged}),
        );
        note(
            &mut core,
            "demo",
            "U-1",
            "snapshot_red",
            json!({"number": 7, "units": ["U-1"]}),
        );
        let ran = rollback_of(&temp, &main, "test ! -f unit.rs")?;
        assert!(matches!(settle_rollback(&mut core, ran, "U-1"), Settled::Signals(_)));
        let events = core.events_after(0);
        let rolled = events.iter().find(|r| r.event().kind == "unit_rolled_back");
        let data = rolled.and_then(|r| r.event().data.clone());
        assert_eq!(data.map(|d| d["snapshot"].clone()), Some(json!(7)));
        Ok(())
    }

    #[test]
    fn a_red_revert_leaves_main_and_the_status() -> Result<(), Box<dyn Error>> {
        let (main, temp, core, _) = settled("red", UnitStatus::Merged, "test -f unit.rs", false)?;
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        assert_eq!(
            State::from_events(core.events_after(0)).status_in("demo", "U-1"),
            Some(UnitStatus::Merged)
        );
        assert!(kinds(&core).contains(&"rollback_failed".to_owned()));
        Ok(())
    }

    #[test]
    fn a_closed_journal_leaves_main() -> Result<(), Box<dyn Error>> {
        let (main, temp, _, settled) = settled("fault", UnitStatus::Merged, "test ! -f unit.rs", true)?;
        assert!(matches!(settled, Settled::Retry(_)));
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        Ok(())
    }
}
