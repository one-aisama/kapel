//! The first test run of a registered existing project: its known red and the plan items to fix it (R-112).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use crate::projectfiles::{ProjectFiles, load_project};
use crate::skeletonrun::run_logged;
use crate::unitdirs::main_tip;
use kapel_core::core::Core;
use kapel_gate::testoutcome::parse_outcomes;
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use kapel_model::outcome::RunOutcome;
use kapel_project::card::ProjectKind;
use kapel_project::registry::registry;
use kapel_project::skeleton::{Part, Skeleton, SkeletonProblem};
use kapel_runs::local::{Limiter, Step};
use kapel_wire::knownredlog::{known_red, record_known_red};
use kapel_wire::plan::plan_change_event;
use serde::Deserialize;
use serde_json::{Value, json};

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
    let names = failing_tests(&log);
    if outcome == RunOutcome::NoResult || (outcome == RunOutcome::Red && names.is_empty()) {
        return Err(format!("the test run is {outcome:?} and names no known red"));
    }
    let names: Vec<String> = names.into_iter().collect();
    record_names(core, name, &json!(files.plan.wave), &tip, &names)
}

/// Records `names` as the known red at `tip`, with a plan item for each name that was not known red before.
fn record_names(core: &mut Core, name: &str, wave: &Value, tip: &str, names: &[String]) -> Result<String, String> {
    let before = known_red(core.events_after(0), name);
    record_known_red(core, name, tip, names).map_err(|e| format!("{e:?}"))?;
    for failing in &before.new_failures(names) {
        let id = format!("known-red-{}", core.next_seq().map_err(|e| format!("{e:?}"))?);
        let parent = ["kapel:R-112".to_owned()];
        let mut event = plan_change_event(name, "added", &id, &parent, Role::Program);
        if let Some(data) = &mut event.data {
            data["title"] = json!(format!("Fix known red: {failing}"));
            data["wave"] = wave.clone();
            data["view"] = json!(false);
        }
        core.record(event).map_err(|e| format!("{e:?}"))?;
    }
    Ok(format!("known red: {}", names.len()))
}

/// The names of the tests whose outcome lines in `log` say they failed.
pub(crate) fn failing_tests(log: &str) -> BTreeSet<String> {
    let failed = parse_outcomes(log).into_iter().filter(|(_, pass)| !pass);
    failed.map(|(failing, _)| failing).collect()
}

/// Whether the test runner of `command` ran to its own end: exit 0 or 1, or 101 of cargo test with no signal.
pub(crate) fn ended_normally(command: &str, exit: Option<i32>, log: &str) -> bool {
    match exit {
        Some(0 | 1) => true,
        Some(101) => command.contains("cargo test") && !log.contains("(signal: "),
        _ => false,
    }
}

/// How many failing tests the note of the tests part names.
const NAMED: usize = 20;

/// Says in the note of the red tests part that only tests failed, which ones and what happens to them.
pub(crate) fn note_failing_tests(notes: &mut [String], names: &BTreeSet<String>) {
    let tests = notes.iter_mut().find(|note| note.starts_with("tests: red"));
    let Some(note) = tests.filter(|_| !names.is_empty()) else {
        return;
    };
    let mut named: Vec<&str> = names.iter().take(NAMED).map(String::as_str).collect();
    let more = format!("and {} more", names.len().saturating_sub(NAMED));
    if names.len() > NAMED {
        named.push(&more);
    }
    let text = format!(
        "the run ended with failing tests only: {}; they will be recorded as known red once the other parts pass; \
         do not change the test command to hide the exit code",
        named.join(", ")
    );
    let at = note.find('\n').unwrap_or(note.len());
    note.insert_str(at, &format!("\n{text}"));
}

/// The key of the Skeleton step event that holds what [`record_step_event`] records as known red.
pub(crate) const STEP_RED: &str = "known_red";

/// For an existing project with no skeleton problem but red tests: when the output of the tests part, handed over
/// from the run of the skeleton, names what fails, under a red or a green exit, counts the tests part as passed and
/// gives the known red for the step event (R-112). Nothing runs a second time.
pub(crate) fn excuse_tests(
    files: &ProjectFiles,
    events: &[Recorded],
    skeleton: &mut Skeleton,
    (tip, log): (&str, Option<&str>),
) -> Result<Option<Value>, String> {
    let existing = registry(events)
        .iter()
        .any(|found| found.card.name == files.file.name && found.card.kind == ProjectKind::Existing);
    let other = |problem: &SkeletonProblem| *problem != SkeletonProblem::Red(Part::Tests);
    if !existing || skeleton.problems().iter().any(other) {
        return Ok(None);
    }
    let (Some(tests), Some(log)) = (&mut skeleton.tests, log) else {
        return Ok(None);
    };
    let names = failing_tests(log);
    if names.is_empty() {
        return Ok(None);
    }
    tests.outcome = Some(RunOutcome::Green);
    Ok(Some(json!({"tip": tip, "names": names, "wave": files.plan.wave})))
}

/// Records the event of a passed template step, then the known red it holds.
pub(crate) fn record_step_event(core: &mut Core, event: Event) -> Result<(), String> {
    let name = event.project.clone();
    let red = event.data.as_ref().and_then(|data| data.get(STEP_RED).cloned());
    core.record(event).map_err(|e| format!("{e:?}"))?;
    let Some(red) = red else {
        return Ok(());
    };
    let tip = red["tip"].as_str().ok_or("the known red has no tip")?;
    let names = Vec::<String>::deserialize(&red["names"]).map_err(|e| e.to_string())?;
    record_names(core, &name, &red["wave"], tip, &names).map(drop)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::wire_register::register_in;
    use crate::wire_skeleton::tests::commit_skeleton;
    use crate::wire_steps::tests::Dir;
    use crate::wire_steps::{StepEnv, record_step};
    use kapel_journal::Who;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step as Template;
    use std::time::Duration;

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
            assert_eq!(draft["parent"], json!(["kapel:R-112"]));
            assert_eq!(draft["title"], format!("Fix known red: {name}"));
        }
        Ok(())
    }

    #[test]
    fn failing_tests_are_known_red_at_the_skeleton_step_of_an_existing_project_only()
    -> Result<(), Box<dyn std::error::Error>> {
        let red = "echo 'test-outcome: a | fail'; exit 1";
        // The command itself hides the exit code of the failing tests.
        let hidden = "(echo 'test-outcome: a | fail'; exit 1) || true";
        let clean = "echo 'test-outcome: a | pass'";
        // The tag, the kind, the test command, whether the step passes and whether `a` is then known red.
        for (tag, kind, tests, passes, recorded) in [
            ("red", ProjectKind::Existing, red, true, true),
            ("red-new", ProjectKind::New, red, false, false),
            ("hidden", ProjectKind::Existing, hidden, true, true),
            ("hidden-new", ProjectKind::New, hidden, true, false),
            ("clean", ProjectKind::Existing, clean, true, false),
        ] {
            let dir = Dir::new(&format!("known-red-step-{tag}"))?;
            commit_skeleton(&dir.0, ["true", "true", tests])?;
            let mut core = Core::open(&dir.0.join("j.jsonl"))?;
            register_in(&mut core, &dir.0, kind)?;
            let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
            core.record(serde_json::from_value(created)?)?;
            let who = Who {
                role: Role::Program,
                session: None,
                env: None,
                model: None,
            };
            for step in Template::all().into_iter().take_while(|s| *s != Template::Skeleton) {
                core.record(step_event("demo", step, who.clone()))?;
            }
            let env = StepEnv {
                claude: "claude".into(),
                limiter: Limiter::default(),
                review_timeout: Duration::from_secs(1),
            };
            let result = record_step(&dir.0, core.events_after(0), who, Template::Skeleton, &env);
            assert_eq!(result.is_ok(), passes, "{tag}: {result:?}");
            if let Ok(event) = result {
                record_step_event(&mut core, event)?;
                let known = known_red(core.events_after(0), "demo");
                assert_eq!(known.new_failures(&["a".to_owned()]).is_empty(), recorded, "{tag}");
                let drafts = core.events_after(0).iter().filter(|r| r.event().kind == "plan_change");
                assert_eq!(drafts.count(), usize::from(recorded), "{tag}");
            }
        }
        Ok(())
    }

    #[test]
    fn only_a_runner_that_ended_normally_has_its_failing_tests_excused() -> Result<(), Box<dyn std::error::Error>> {
        for (tag, exit, passes) in [
            ("one", 1, true),
            ("two", 2, false),
            ("signal", 139, false),
            ("cargo", 101, false),
        ] {
            let dir = Dir::new(&format!("known-red-exit-{tag}"))?;
            let tests = format!("echo 'test-outcome: a | fail'; exit {exit}");
            commit_skeleton(&dir.0, ["true", "true", &tests])?;
            let result = skeleton_step(&dir)?;
            assert_eq!(result.is_ok(), passes, "{tag}: {result:?}");
        }
        assert!(ended_normally("cargo test -q", Some(101), "test a ... FAILED"));
        assert!(!ended_normally(
            "cargo test",
            Some(101),
            "process didn't exit successfully (signal: 11)"
        ));
        assert!(!ended_normally("pytest", None, ""));
        Ok(())
    }

    #[test]
    fn the_refusal_says_only_tests_failed_when_the_build_is_red_too() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("known-red-note")?;
        commit_skeleton(&dir.0, ["exit 1", "true", "echo 'test-outcome: a | fail'; exit 1"])?;
        let Err(refused) = skeleton_step(&dir)? else {
            return Err("a red build passed".into());
        };
        let note = "tests: red\nthe run ended with failing tests only: a; they will be recorded as known red once the \
                    other parts pass; do not change the test command to hide the exit code\n";
        assert!(refused.contains(note), "{refused}");
        let crashed = Dir::new("known-red-note-crashed")?;
        commit_skeleton(&crashed.0, ["exit 1", "true", "echo 'test-outcome: a | fail'; exit 2"])?;
        let Err(refused) = skeleton_step(&crashed)? else {
            return Err("a red build passed".into());
        };
        assert!(!refused.contains("failing tests only"), "{refused}");
        Ok(())
    }

    /// The Skeleton step of the committed existing project in `dir`.
    fn skeleton_step(dir: &Dir) -> Result<Result<Event, String>, Box<dyn std::error::Error>> {
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register_in(&mut core, &dir.0, ProjectKind::Existing)?;
        let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        for step in Template::all().into_iter().take_while(|s| *s != Template::Skeleton) {
            core.record(step_event("demo", step, who.clone()))?;
        }
        let env = StepEnv {
            claude: "claude".into(),
            limiter: Limiter::default(),
            review_timeout: Duration::from_secs(1),
        };
        Ok(record_step(&dir.0, core.events_after(0), who, Template::Skeleton, &env))
    }

    #[test]
    fn the_tests_of_an_existing_project_run_once_at_the_skeleton_step() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("known-red-once")?;
        // The name of the failing test is the name of the folder the run happened in, so it tells which run was read.
        let tests = "echo \"test-outcome: $(basename \"$PWD\") | fail\"; exit 1";
        commit_skeleton(&dir.0, ["true", "true", tests])?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        register_in(&mut core, &dir.0, ProjectKind::Existing)?;
        let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        for step in Template::all().into_iter().take_while(|s| *s != Template::Skeleton) {
            core.record(step_event("demo", step, who.clone()))?;
        }
        let env = StepEnv {
            claude: "claude".into(),
            limiter: Limiter::default(),
            review_timeout: Duration::from_secs(1),
        };
        let event = record_step(&dir.0, core.events_after(0), who, Template::Skeleton, &env)?;
        let red = event.data.as_ref().map(|data| data[STEP_RED]["names"].to_string());
        assert!(red.is_some_and(|names| names.contains("skeleton-tests")), "{event:?}");
        Ok(())
    }
}
