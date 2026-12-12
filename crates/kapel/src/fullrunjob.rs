//! The steps of a full run after a merge, and the reuse of an input that ran green (R-078, R-055).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread::JoinHandle;

use kapel_core::core::Core;
use kapel_gate::steps::Gate;
use kapel_journal::{Event, Recorded, State, Who};
use kapel_model::{Role, UnitStatus};
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_runs::local::{GateRun, Limiter, Step};
use kapel_wire::systemchecks::{SystemCheck, system_checks_when};
use kapel_wire::unitclone::create_unit_folder;

use crate::busymove::{Candidate, run_over};
use crate::checkretire::retired_checks;
use crate::gatejob::{FromJournal, gate_steps, tracked_files, with_system_checks};
use crate::gatejudge::KnownJudge;
use crate::mergejob::{merge_sandbox, run_known};
use crate::remoteclone::RemoteRepo;
use crate::remoteclone::core_git;
use crate::retryplace::{LOCAL_DEVICE, SplitRun};
use crate::suite::Suites;

/// The gate steps of the project, the system checks of the merged units, then the plan check of
/// every merged and every done unit (once per distinct command): a later merge may break an earlier unit's check.
/// The check of a retired unit is no step.
/// System checks that cannot be told stay the never-run step, so the run is not green.
pub fn full_steps(project: &LocalProject, plan: &PlanFile, merged: &[String], events: &[Recorded]) -> Vec<Step> {
    let mut checks: Result<Vec<SystemCheck>, _> = Ok(Vec::new());
    let flag = |key: &str| key == "user_interface" && project.user_interface;
    for unit in merged {
        match (system_checks_when(&project.name, unit, events, &flag), &mut checks) {
            (Ok(found), Ok(all)) => {
                let fresh: Vec<_> = found
                    .into_iter()
                    .filter(|new| !all.iter().any(|old| old.id == new.id))
                    .collect();
                all.extend(fresh);
            }
            (Err(error), _) => checks = Err(error),
            (Ok(_), Err(_)) => {}
        }
    }
    let mut steps = with_system_checks(gate_steps(project, "", 600), "", checks, 600);
    let longest = steps.iter().map(|step| step.timeout_secs).max().unwrap_or(600);
    let state = State::from_events(events);
    let kept =
        |id: &str| merged.iter().any(|m| m == id) || state.status_in(&project.name, id) == Some(UnitStatus::Done);
    let retired = retired_checks(plan, merged, events, &project.name);
    let live = |id: &str| !retired.iter().any(|one| one.unit == id);
    for unit in plan.units.iter().filter(|unit| kept(&unit.id) && live(&unit.id)) {
        let run = unit.check.trim();
        if !run.is_empty() && !steps.iter().any(|step| step.run == run) {
            steps.push(Step {
                name: format!("unit check {}", unit.id),
                run: run.to_owned(),
                heavy: true,
                timeout_secs: longest,
            });
        }
    }
    steps
}

/// True only when a `merge_checked` event for exactly `head` and `env_version` holds every
/// command of `steps` as green, and none of them is blank.
pub fn reused(events: &[Recorded], head: &str, env_version: &str, steps: &[String]) -> bool {
    if steps.iter().any(|run| run.trim().is_empty()) {
        return false;
    }
    events.iter().map(Recorded::event).any(|event| {
        let data = event.data.as_ref();
        let green = data.and_then(|data| data.get("steps")?.as_array());
        event.kind == "merge_checked"
            && event.commit.as_deref() == Some(head)
            && data.and_then(|data| data.get("env_version")?.as_str()) == Some(env_version)
            && green.is_some_and(|green| {
                steps
                    .iter()
                    .all(|run| green.iter().any(|one| one.as_str() == Some(run)))
            })
    })
}

/// Journals that the merge commit `commit` ran `steps` green under `env_version`; a failed write
/// is only printed, the fault stays set in the core.
pub fn record_merge_checked(core: &mut Core, project: &str, commit: &str, env_version: &str, steps: &[String]) {
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    let event = Event {
        seq: 0,
        kind: "merge_checked".to_owned(),
        project: project.to_owned(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: Some(commit.to_owned()),
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(serde_json::json!({"env_version": env_version, "steps": steps})),
    };
    if let Err(error) = core.record(event) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

/// Takes the changes of the merge commits `reverts` out of the work files of `folder`, without a commit.
fn revert_in(folder: &Path, reverts: &[String]) -> Result<(), String> {
    if reverts.is_empty() {
        return Ok(());
    }
    let mut git = Command::new("git");
    git.arg("-C").arg(folder).args(["-c", "core.hooksPath=/dev/null"]);
    git.args(["-c", "user.name=Kapel", "-c", "user.email=kapel@localhost"]);
    git.args(["revert", "--no-commit", "-m", "1"]).args(reverts);
    let output = git.output().map_err(|error| error.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
}

/// Commits `head` less the merge commits `reverts` in `folder`, a clone at `head`, and gives the new head;
/// without reverts it is `head`.
pub(crate) fn commit_reverts(folder: &Path, head: &str, reverts: &[String]) -> Result<String, String> {
    if reverts.is_empty() {
        return Ok(head.to_owned());
    }
    revert_in(folder, reverts)?;
    let mut commit = vec!["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false"];
    commit.extend(["-c", "user.name=Kapel", "-c", "user.email=kapel@localhost"]);
    commit.extend(["commit", "-q", "--allow-empty", "-m", "Reverts of a probe"]);
    core_git(folder, &commit)?;
    let new = core_git(folder, &["rev-parse", "HEAD"])?;
    Ok(String::from_utf8_lossy(&new).trim().to_owned())
}

/// Runs `steps` on a fresh clone of `head` less the merge commits `reverts` in `folder`, in the sandbox of
/// the merge gate, and removes the clone. No clone, revert or sandbox gives a planned gate, never green.
/// A busy limiter is waited for, and sets `waited`.
#[allow(clippy::too_many_arguments, reason = "each is one input of the thread")]
pub fn spawn_full_run(
    repo: PathBuf,
    folder: PathBuf,
    head: String,
    reverts: Vec<String>,
    steps: Vec<Step>,
    limiter: Limiter,
    project: String,
    waited: Arc<AtomicBool>,
    suites: Suites,
) -> JoinHandle<GateRun> {
    let job = (repo, folder, head, reverts);
    let by = (suites, FromJournal::default());
    spawn_judged_run(job, steps, limiter, project, waited, (by, BTreeMap::new()))
}

/// [`spawn_full_run`] whose red steps are judged by the quarantined tests and the known red of
/// `journal`; no files are changed by a full run, so the linter excuses a red naming tracked files (R-112).
pub(crate) fn spawn_judged_run(
    (repo, folder, head, reverts): (PathBuf, PathBuf, String, Vec<String>),
    steps: Vec<Step>,
    limiter: Limiter,
    project: String,
    waited: Arc<AtomicBool>,
    ((suites, journal), fleet): ((Suites, FromJournal), BTreeMap<String, Arc<RemoteRepo>>),
) -> JoinHandle<GateRun> {
    std::thread::spawn(move || {
        let planned = |steps: &[Step]| GateRun {
            gate: Gate::planned(steps.iter().map(|step| step.name.as_str())),
            prepare_output: None,
            crashed: Vec::new(),
            limiter_busy: false,
            unstarted: Vec::new(),
            missing_tools: Vec::new(),
            missing_steps: Vec::new(),
        };
        if let Err(error) = create_unit_folder(&repo, &folder, "full-run", &head) {
            eprintln!("kapel: no full run for {head:?}: {error}");
            return planned(&steps);
        }
        let run = match revert_in(&folder, &reverts) {
            Ok(()) => match merge_sandbox(crate::wingate::sandbox(), &project, &folder) {
                Some(sandbox) if fleet.is_empty() => {
                    let by = (&suites, &journal);
                    run_known(
                        &folder,
                        &steps,
                        by,
                        (&limiter, &sandbox, Some(&waited)),
                        Some(Vec::new()),
                    )
                }
                Some(sandbox) => {
                    let lint = journal
                        .known
                        .as_ref()
                        .map(|_| (tracked_files(&folder), Some(Vec::new())));
                    let split = SplitRun {
                        repo: &folder,
                        folder: &folder,
                        unit: "full-run",
                        commit: &head,
                        suites: &suites,
                        judge: KnownJudge::of(journal.clone(), lint),
                    };
                    let by = (&suites, &journal);
                    let local = || run_known(&folder, &steps, by, (&limiter, &sandbox, None), Some(Vec::new()));
                    let local: Candidate<'_> = (LOCAL_DEVICE.to_owned(), Box::new(local));
                    let tools = (&split, &steps[..], (&limiter, &sandbox));
                    run_over((None, &fleet), Some(local), tools, &waited)
                }
                None => planned(&steps),
            },
            Err(error) => {
                eprintln!("kapel: no full run for {head:?}, its revert failed: {error}");
                planned(&steps)
            }
        };
        // A failed removal must not change the result of the run.
        drop(std::fs::remove_dir_all(&folder));
        crate::mergejob::remove_reports(&folder);
        run
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_plan::parse_plan;
    use kapel_project::localproject::parse_project;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const PROJECT: &str = r#"
        name = "demo"
        plan = "plan.toml"
        requirements = "requirements.md"
        main_branch = "main"
        units_folder = "units"
        required_systems = ["linux"]
        env_version = "1"
        roles = { executor = { model = "a", effort = "medium" }, reviewer = { model = "b", effort = "high" } }
        [[gate]]
        name = "fmt"
        run = "fmt it"
        heavy = false
        timeout = 60
    "#;

    fn unit(id: &str, check: &str) -> String {
        format!(
            "[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\ncheck = \"{check}\"\n"
        )
    }

    #[test]
    fn the_steps_of_two_merged_units_hold_each_check_once() -> Outcome {
        let project = parse_project(PROJECT)?;
        let plan = parse_plan(&format!(
            "wave = 1\n{}{}{}",
            unit("U-1", "a"),
            unit("U-2", "a"),
            unit("U-3", "c")
        ))
        .map_err(|e| format!("{e:?}"))?;
        let merged = ["U-1".to_owned(), "U-2".to_owned()];
        let steps = full_steps(&project, &plan, &merged, &[]);
        let got: Vec<_> = steps
            .iter()
            .map(|s| (s.name.as_str(), s.run.as_str(), s.heavy, s.timeout_secs))
            .collect();
        assert_eq!(got, [("fmt", "fmt it", false, 60), ("unit check U-1", "a", true, 60)]);
        Ok(())
    }

    #[test]
    fn the_steps_hold_the_check_of_a_done_unit() -> Outcome {
        let project = parse_project(PROJECT)?;
        let plan =
            parse_plan(&format!("wave = 1\n{}{}", unit("U-1", "a"), unit("U-2", "c"))).map_err(|e| format!("{e:?}"))?;
        let temp = std::env::temp_dir().join(format!("kapel-fullrun-done-{}", std::process::id()));
        std::fs::create_dir_all(&temp)?;
        let mut core = Core::open(&temp.join("journal.jsonl"))?;
        let who = serde_json::json!({"role": "program"});
        let data = serde_json::json!({"status": UnitStatus::Done});
        let event =
            serde_json::json!({"seq": 0, "kind": "status", "project": "demo", "who": who, "unit": "U-1", "data": data});
        core.record(serde_json::from_value(event)?)?;
        let steps = full_steps(&project, &plan, &[], core.events_after(0));
        let runs: Vec<_> = steps.iter().map(|s| s.run.as_str()).collect();
        assert_eq!(runs, ["fmt it", "a"]);
        drop(std::fs::remove_dir_all(&temp));
        Ok(())
    }

    #[test]
    fn the_check_of_a_unit_whose_file_a_merged_unit_removed_is_no_step() -> Outcome {
        let project = parse_project(PROJECT)?;
        let plan = parse_plan(&format!(
            "wave = 1\n{}{}{}",
            unit("U-001-F3", "python3 -m pytest -q tests/test_skeleton.py"),
            unit("U-005", "cargo test"),
            unit("U-006", "python3 -m pytest -q tests/test_other.py"),
        ))
        .map_err(|e| format!("{e:?}"))?;
        let temp = std::env::temp_dir().join(format!("kapel-fullrun-retired-{}", std::process::id()));
        std::fs::create_dir_all(&temp)?;
        let mut core = Core::open(&temp.join("journal.jsonl"))?;
        let who = serde_json::json!({"role": "program"});
        let data = serde_json::json!({"removed": ["tests/test_skeleton.py"], "added": []});
        let event = serde_json::json!({
            "seq": 0, "kind": "merge_removed", "project": "demo", "who": who, "unit": "U-005", "data": data
        });
        core.record(serde_json::from_value(event)?)?;
        let merged = ["U-001-F3".to_owned(), "U-005".to_owned(), "U-006".to_owned()];
        let steps = full_steps(&project, &plan, &merged, core.events_after(0));
        let names: Vec<_> = steps.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["fmt", "unit check U-005", "unit check U-006"]);
        let without = full_steps(&project, &plan, &merged[..1], core.events_after(0));
        assert!(without.iter().any(|s| s.name == "unit check U-001-F3"));
        drop(std::fs::remove_dir_all(&temp));
        Ok(())
    }

    #[test]
    fn reuse_needs_a_superset_the_same_commit_and_the_same_env_version() -> Outcome {
        let temp = std::env::temp_dir().join(format!("kapel-fullrun-{}", std::process::id()));
        std::fs::create_dir_all(&temp)?;
        let mut core = Core::open(&temp.join("journal.jsonl"))?;
        let ran = ["a".to_owned(), "b".to_owned()];
        record_merge_checked(&mut core, "demo", "c1", "1", &ran);
        let events = core.events_after(0);
        let want = |head, env, steps: &[&str]| {
            reused(
                events,
                head,
                env,
                &steps.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
            )
        };
        assert!(want("c1", "1", &["a"]) && want("c1", "1", &["b", "a"]));
        assert!(!want("c1", "1", &["a", "c"]) && !want("c2", "1", &["a"]) && !want("c1", "2", &["a"]));
        assert!(!want("c1", "1", &["a", " "]));
        drop(std::fs::remove_dir_all(&temp));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_thread_run_is_green_red_or_no_result() -> Outcome {
        use kapel_model::RunOutcome;
        let temp = std::env::temp_dir().join(format!("kapel-fullrun-thread-{}", std::process::id()));
        let repo = temp.join("repo");
        std::fs::create_dir_all(&repo)?;
        std::fs::write(repo.join("a.txt"), "a\n")?;
        let git = |args: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .output()?;
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
        };
        git(&["init", "-q"])?;
        git(&["add", "a.txt"])?;
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "-m",
            "a",
        ])?;
        let head = git(&["rev-parse", "HEAD"])?;
        let run = |head: &str, check: &str| {
            let step = Step {
                name: "s".to_owned(),
                run: check.to_owned(),
                heavy: false,
                timeout_secs: 30,
            };
            let (folder, limiter) = (temp.join("clone"), Limiter::default());
            let thread = spawn_full_run(
                repo.clone(),
                folder,
                head.to_owned(),
                Vec::new(),
                vec![step],
                limiter,
                "demo".to_owned(),
                Arc::default(),
                Suites::default(),
            );
            thread.join().map(|run| run.gate.outcome())
        };
        assert!(matches!(run(&head, "test -f a.txt"), Ok(RunOutcome::Green)));
        assert!(matches!(run(&head, "test -f b.txt"), Ok(RunOutcome::Red)));
        assert!(matches!(run("no-such-commit", "true"), Ok(RunOutcome::NoResult)));
        assert!(!temp.join("clone").exists());
        drop(std::fs::remove_dir_all(&temp));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_run_with_a_known_red_excuses_a_red_linter_that_names_only_tracked_files() -> Outcome {
        use kapel_model::RunOutcome;
        let temp = std::env::temp_dir().join(format!("kapel-fullrun-known-{}", std::process::id()));
        let repo = temp.join("repo");
        std::fs::create_dir_all(&repo)?;
        std::fs::write(repo.join("a.txt"), "a\n")?;
        let git = |args: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .output()?;
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
        };
        git(&["init", "-q"])?;
        git(&["add", "a.txt"])?;
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "-m",
            "a",
        ])?;
        let head = git(&["rev-parse", "HEAD"])?;
        let step = Step {
            name: "lint".to_owned(),
            run: "echo a.txt: bad; exit 1".to_owned(),
            heavy: false,
            timeout_secs: 30,
        };
        let known = FromJournal {
            known: Some(kapel_gate::knownred::KnownRed::from_names(&[])),
            ..FromJournal::default()
        };
        for (journal, want) in [(known, RunOutcome::Green), (FromJournal::default(), RunOutcome::Red)] {
            let job = (repo.clone(), temp.join("clone"), head.clone(), Vec::new());
            let by = ((Suites::default(), journal), BTreeMap::new());
            let thread = spawn_judged_run(
                job,
                vec![step.clone()],
                Limiter::default(),
                "demo".to_owned(),
                Arc::default(),
                by,
            );
            assert_eq!(thread.join().map(|run| run.gate.outcome()).ok(), Some(want));
        }
        drop(std::fs::remove_dir_all(&temp));
        Ok(())
    }
}
