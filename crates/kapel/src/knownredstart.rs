//! The first test run of a registered existing project: its known red and the plan items to fix it (R-112).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use crate::projectfiles::{ProjectFiles, load_project};
use crate::skeletonrun::run_logged;
use crate::unitdirs::main_tip;
use kapel_core::core::Core;
use kapel_gate::testoutcome::parse_outcomes;
use kapel_model::Role;
use kapel_model::outcome::RunOutcome;
use kapel_runs::local::{Limiter, Step};
use kapel_wire::knownredlog::record_known_red;
use kapel_wire::plan::plan_change_event;
use serde_json::json;

/// [`record_start`] as the text told after a registration; the project stays registered when its test run fails.
pub(crate) fn tell_start(core: &mut Core, folder: &Path, limiter: Result<Limiter, String>) -> String {
    let red = limiter.and_then(|limiter| record_start(core, folder, &limiter));
    red.unwrap_or_else(|e| format!("no known red: {e}"))
}

/// [`first_run`] and [`record_run`] in one go, for a core that nothing else waits for.
fn record_start(core: &mut Core, folder: &Path, limiter: &Limiter) -> Result<String, String> {
    record_run(core, first_run(folder, limiter)?)
}

/// The ended first test run of a project, not yet recorded.
struct FirstRun {
    files: ProjectFiles,
    tip: String,
    outcome: RunOutcome,
    log: String,
}

/// A first test run on its own thread.
pub(crate) struct Started(JoinHandle<Result<FirstRun, String>>);

/// Starts the first test run of the project of `folder` and does not wait for it.
pub(crate) fn start(folder: PathBuf, limiter: Limiter) -> Started {
    Started(std::thread::spawn(move || first_run(&folder, &limiter)))
}

/// Records each run of `running` that has ended and takes it off the list; a failure is printed.
pub(crate) fn record_ended(core: &mut Core, running: &mut Vec<Started>) {
    let all = std::mem::take(running).into_iter();
    let (ended, still): (Vec<_>, Vec<_>) = all.partition(|run| run.0.is_finished());
    *running = still;
    for Started(thread) in ended {
        let run = thread.join().map_err(|_| "the test run panicked".to_owned());
        if let Err(error) = run.and_then(|run| record_run(core, run?)) {
            eprintln!("kapel serve: no known red: {error}");
        }
    }
}

/// Runs the gate step `test` of the project of `folder` once on the tip of its main branch.
fn first_run(folder: &Path, limiter: &Limiter) -> Result<FirstRun, String> {
    let files = load_project(folder)?;
    let test = files.file.gate.iter().find(|s| s.name == "test" && s.list.is_none());
    let test = test.ok_or("the gate has no step `test` with one command")?;
    let step = Step {
        name: test.name.clone(),
        run: test.run.clone(),
        heavy: test.heavy,
        timeout_secs: test.timeout,
    };
    let branch = &files.file.main_branch;
    let tip = main_tip(&files.repo, branch).ok_or_else(|| format!("no tip of branch {branch}"))?;
    let (outcome, log) = run_logged(&files, limiter, &tip, "known-red", step)?;
    Ok(FirstRun {
        files,
        tip,
        outcome,
        log,
    })
}

/// Records the failing tests of `run` as known red and drafts one plan item with parent R-112 for each; a run
/// with no result, or a red one that names no test, records no known red.
fn record_run(core: &mut Core, run: FirstRun) -> Result<String, String> {
    let FirstRun {
        files,
        tip,
        outcome,
        log,
    } = run;
    let name = &files.file.name;
    let failed = parse_outcomes(&log).into_iter().filter(|(_, pass)| !pass);
    let names: BTreeSet<String> = failed.map(|(failing, _)| failing).collect();
    if outcome == RunOutcome::NoResult || (outcome == RunOutcome::Red && names.is_empty()) {
        return Err(format!("the test run is {outcome:?} and names no known red"));
    }
    let names: Vec<String> = names.into_iter().collect();
    record_known_red(core, name, &tip, &names).map_err(|e| format!("{e:?}"))?;
    for failing in &names {
        let id = format!("known-red-{}", core.next_seq().map_err(|e| format!("{e:?}"))?);
        let parent = ["R-112".to_owned()];
        let mut event = plan_change_event(name, "added", &id, &parent, Role::Program);
        if let Some(data) = &mut event.data {
            data["title"] = json!(format!("Fix known red: {failing}"));
            data["wave"] = json!(files.plan.wave);
            data["view"] = json!(false);
        }
        core.record(event).map_err(|e| format!("{e:?}"))?;
    }
    Ok(format!("known red: {}", names.len()))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::wire_register::register_in;
    use crate::wire_skeleton::tests::commit_skeleton;
    use crate::wire_steps::tests::Dir;
    use kapel_project::card::ProjectKind;

    #[test]
    fn five_failing_tests_give_one_known_red_event_and_five_item_drafts() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("known-red-start")?;
        // The first failure is followed by more output than the journaled outcomes read.
        let tests = "echo 'test-outcome: a | fail'; head -c 300000 /dev/zero | tr '\\0' x; echo; \
                     for n in b c d e; do echo \"test-outcome: $n | fail\"; done; echo 'test-outcome: f | pass'; exit 1";
        commit_skeleton(&dir.0, ["true", "true", tests])?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register_in(&mut core, &dir.0, ProjectKind::Existing)?;
        let told = tell_start(&mut core, &dir.0, Ok(Limiter::default()));
        assert_eq!(told, "known red: 5");
        let events = core.events_after(0).iter().map(|r| r.event());
        let data = |kind: &str| -> Vec<_> {
            let of_kind = events.clone().filter(|e| e.kind == kind);
            of_kind.filter_map(|e| e.data.clone()).collect()
        };
        let red = data("known_red_recorded");
        assert_eq!(red.len(), 1);
        assert_eq!(red[0]["names"], json!(["a", "b", "c", "d", "e"]));
        let drafts = data("plan_change");
        assert_eq!(drafts.len(), 5);
        for (draft, name) in drafts.iter().zip(["a", "b", "c", "d", "e"]) {
            assert_eq!(draft["parent"], json!(["R-112"]));
            assert_eq!(draft["title"], format!("Fix known red: {name}"));
        }
        Ok(())
    }
}
