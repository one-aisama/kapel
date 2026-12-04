//! The fast checks of a commit: the ask, the listed steps, their run on a fresh clone (R-050, R-052, R-053).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;

use kapel_code::mapfs::{MapState, rebuild_map};
use kapel_gate::selection::Selection;
use kapel_gate::steps::Gate;
use kapel_project::fastchecks::FastChecks;
use kapel_project::localproject::GateStep;
use kapel_runs::local::{Limiter, Step};
use kapel_runs::sandbox::Sandbox;
use kapel_wire::unitclone::create_unit_folder;

use crate::fastselect::{select_tests, test_step};
use crate::stepoutput::{StepOutput, run_step};

/// What the fast checks of one commit are run from.
#[derive(Debug, Clone)]
pub struct FastAsk {
    pub repo: PathBuf,
    pub units: PathBuf,
    pub unit: String,
    /// The change `base..commit` is what the checks are about.
    pub base: String,
    pub commit: String,
    pub checks: FastChecks,
    /// The unit's own check from the plan; blank means none.
    pub unit_check: String,
    pub code_map: Option<String>,
    /// Time limit of the unit check when no fast step declares one.
    pub default_timeout_secs: u64,
    pub limiter: Limiter,
    pub project: String,
}

/// How the fast checks ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastRun {
    /// Every step in order; one that did not run has no exit code.
    pub gate: Gate,
    /// The end of the output of the first red step.
    pub red_output: Option<String>,
    pub limiter_busy: bool,
}

enum Part<'a> {
    Command(Step),
    /// With the wider command.
    Tests(&'a GateStep),
    CodeMap(&'a str),
}

impl Part<'_> {
    /// The planned name; the test step takes the name of the command it then runs.
    fn name(&self) -> &str {
        match self {
            Part::Command(step) => &step.name,
            Part::Tests(wider) => &wider.name,
            Part::CodeMap(_) => "code reference",
        }
    }
}

/// Runs the listed steps, the tests and the code reference on a fresh clone of exactly the commit under `units`, never in the
/// agent's folder, and removes the clone. They stop after the first step that is not green.
/// A clone that cannot be made gives no result.
pub fn spawn_fast(ask: FastAsk) -> JoinHandle<FastRun> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::thread::spawn(move || {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("fast-{}-{}-{number}", ask.unit, std::process::id());
        let folder = ask.units.join(name);
        let commands = fast_steps(&ask).into_iter().map(Part::Command);
        let tests = ask.checks.wider.iter().map(Part::Tests);
        let map = ask.code_map.as_deref().map(Part::CodeMap);
        let parts: Vec<Part> = commands.chain(tests).chain(map).collect();
        let mut run = FastRun {
            gate: Gate::planned(parts.iter().map(Part::name)),
            red_output: None,
            limiter_busy: false,
        };
        if let Err(error) = create_unit_folder(&ask.repo, &folder, &ask.unit, &ask.commit) {
            eprintln!("kapel: no fast checks for unit {:?}: {error}", ask.unit);
            return run;
        }
        let sandbox = Sandbox {
            project: Some(ask.project.clone()),
            ..crate::wingate::sandbox()
        };
        for (part, result) in parts.into_iter().zip(&mut run.gate.steps) {
            let ended = match part {
                Part::Command(step) => run_step(&folder, step, &ask.limiter, &sandbox),
                Part::Tests(wider) => {
                    let step = tests_step(&folder, &ask, wider, &sandbox);
                    result.name.clone_from(&step.name);
                    run_step(&folder, step, &ask.limiter, &sandbox)
                }
                Part::CodeMap(map) => code_reference(&folder, map),
            };
            result.exit = ended.exit;
            run.limiter_busy = ended.limiter_busy;
            if ended.exit != Some(0) {
                run.red_output = ended.output.filter(|_| ended.exit.is_some());
                break;
            }
        }
        // A failed removal must not change the result.
        drop(fs::remove_dir_all(&folder));
        run
    })
}

/// The after-edit steps, the declared fast steps, then the unit check when it is not blank.
pub fn fast_steps(ask: &FastAsk) -> Vec<Step> {
    let declared = ask.checks.after_edit.iter().chain(&ask.checks.steps);
    let longest = declared.clone().map(|step| step.timeout).max();
    let mut steps: Vec<Step> = declared
        .map(|step| Step {
            name: step.name.clone(),
            run: step.run.clone(),
            heavy: step.heavy,
            timeout_secs: step.timeout,
        })
        .collect();
    if !ask.unit_check.trim().is_empty() {
        steps.push(Step {
            name: "unit check".to_owned(),
            run: ask.unit_check.clone(),
            heavy: true,
            timeout_secs: longest.unwrap_or(ask.default_timeout_secs),
        });
    }
    steps
}

/// The tests selected from the change; the wider command without a select command.
fn tests_step(folder: &Path, ask: &FastAsk, wider: &GateStep, sandbox: &Sandbox) -> Step {
    let selection = ask.checks.select.as_ref().map_or(Selection::Empty, |select| {
        select_tests(folder, &ask.base, &ask.commit, select, &ask.limiter, sandbox)
    });
    let selected = ask.checks.selected.as_ref().unwrap_or(wider);
    test_step(&selection, selected, wider)
}

/// Rebuilds the code map in the clone; red when that fails.
fn code_reference(folder: &Path, map: &str) -> StepOutput {
    let path = folder.join(map);
    // This runs outside the sandbox: a linked folder of the commit must not lead the write away.
    let parent = path.parent().map(fs::canonicalize);
    let inside = matches!(
        (parent, fs::canonicalize(folder)),
        (Some(Ok(parent)), Ok(root)) if parent.starts_with(&root)
    );
    let failed = match inside.then(|| rebuild_map(folder, &path)) {
        Some(Ok(MapState::Fresh)) => None,
        Some(Ok(state)) => Some(format!("{state:?}")),
        Some(Err(error)) => Some(error.to_string()),
        None => Some("the folder of the code map is not inside the clone".to_owned()),
    };
    StepOutput {
        exit: Some(i32::from(failed.is_some())),
        limiter_busy: false,
        output: failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(name: &str, timeout: u64) -> GateStep {
        GateStep {
            name: name.to_owned(),
            run: format!("run-{name}"),
            list: None,
            heavy: false,
            windows: false,
            timeout,
        }
    }

    fn ask(after_edit: Vec<GateStep>, steps: Vec<GateStep>, unit_check: &str) -> FastAsk {
        FastAsk {
            repo: PathBuf::from("repo"),
            units: PathBuf::from("units"),
            unit: "U-1".to_owned(),
            base: "base".to_owned(),
            commit: "commit".to_owned(),
            checks: FastChecks {
                after_edit,
                steps,
                select: None,
                selected: None,
                wider: None,
            },
            unit_check: unit_check.to_owned(),
            code_map: None,
            default_timeout_secs: 70,
            limiter: Limiter::default(),
            project: "demo".to_owned(),
        }
    }

    fn listed(ask: &FastAsk) -> Vec<(String, String, bool, u64)> {
        let steps = fast_steps(ask).into_iter();
        steps
            .map(|step| (step.name, step.run, step.heavy, step.timeout_secs))
            .collect()
    }

    fn want(name: &str, run: &str, heavy: bool, timeout: u64) -> (String, String, bool, u64) {
        (name.to_owned(), run.to_owned(), heavy, timeout)
    }

    #[test]
    fn after_edit_steps_then_fast_steps_then_the_unit_check_with_the_longest_limit() {
        let ask = ask(vec![step("lint", 10)], vec![step("build", 40)], "check");
        let wanted = [
            want("lint", "run-lint", false, 10),
            want("build", "run-build", false, 40),
            want("unit check", "check", true, 40),
        ];
        assert_eq!(listed(&ask), wanted);
    }

    #[test]
    fn a_blank_unit_check_is_not_listed() {
        let ask = ask(vec![], vec![step("build", 40)], " \n");
        assert_eq!(listed(&ask), [want("build", "run-build", false, 40)]);
    }

    #[test]
    fn without_declared_steps_the_unit_check_gets_the_default_limit() {
        let ask = ask(vec![], vec![], "check");
        assert_eq!(listed(&ask), [want("unit check", "check", true, 70)]);
    }

    #[cfg(target_os = "linux")]
    mod fresh_clone {
        use super::*;
        use crate::testdir::TestDir;
        use kapel_model::RunOutcome;
        use std::io;
        use std::path::Path;
        use std::process::Command;

        fn running(name: &str, run: &str) -> GateStep {
            GateStep {
                run: run.to_owned(),
                ..step(name, 30)
            }
        }

        /// A repository of one empty commit with an untracked file, and an ask that is green.
        fn repo_ask(dir: &Path) -> io::Result<FastAsk> {
            let repo = dir.join("repo");
            fs::create_dir_all(&repo)?;
            let git = |args: &[&str]| {
                let mut git = Command::new("git");
                git.arg("-C").arg(&repo);
                git.args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"]);
                git.args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]);
                git.args(args).status().map(|status| assert!(status.success()))
            };
            git(&["init", "-q"])?;
            git(&["commit", "-q", "--allow-empty", "-m", "base"])?;
            fs::write(repo.join("untracked"), "")?;
            let lint = running("lint", "true");
            let build = running("build", "true");
            Ok(FastAsk {
                repo,
                units: dir.join("units"),
                commit: "HEAD".to_owned(),
                ..ask(vec![lint], vec![build], "test ! -e untracked && touch made")
            })
        }

        fn fast(ask: &FastAsk) -> io::Result<FastRun> {
            let run = spawn_fast(ask.clone()).join();
            run.map_err(|_| io::Error::other("panic"))
        }

        fn exits(run: &FastRun) -> Vec<(&str, Option<i32>)> {
            let steps = run.gate.steps.iter();
            steps.map(|step| (step.name.as_str(), step.exit)).collect()
        }

        #[test]
        fn all_steps_run_in_order_in_a_clone_that_is_removed() -> io::Result<()> {
            let dir = TestDir::new("kapel-fastjob", "green")?;
            let run = fast(&repo_ask(&dir)?)?;
            let names = ["lint", "build", "unit check"];
            assert_eq!(exits(&run), names.map(|name| (name, Some(0))));
            assert_eq!(run.red_output, None);
            assert_eq!(fs::read_dir(dir.join("units"))?.count(), 0);
            assert!(!dir.join("repo/made").exists());
            Ok(())
        }

        #[test]
        fn a_red_after_edit_step_stops_the_rest_and_gives_its_output() -> io::Result<()> {
            let dir = TestDir::new("kapel-fastjob", "lint")?;
            let mut ask = repo_ask(&dir)?;
            ask.checks.after_edit = vec![running("lint", "echo broken >&2; exit 2")];
            let run = fast(&ask)?;
            let want = [("lint", Some(2)), ("build", None), ("unit check", None)];
            assert_eq!(exits(&run), want);
            assert_eq!(run.red_output.as_deref(), Some("broken\n"));
            Ok(())
        }

        #[test]
        fn a_red_unit_check_is_red() -> io::Result<()> {
            let dir = TestDir::new("kapel-fastjob", "check")?;
            let mut ask = repo_ask(&dir)?;
            ask.unit_check = "exit 3".to_owned();
            let run = fast(&ask)?;
            assert_eq!(run.gate.outcome(), RunOutcome::Red);
            assert_eq!(exits(&run)[2], ("unit check", Some(3)));
            Ok(())
        }

        #[test]
        fn an_empty_selection_runs_the_wider_command() -> io::Result<()> {
            let dir = TestDir::new("kapel-fastjob", "wider")?;
            let mut ask = repo_ask(&dir)?;
            ask.base = "HEAD".to_owned();
            ask.checks.select = Some(running("select", "true"));
            ask.checks.selected = Some(running("selected", "true"));
            ask.checks.wider = Some(running("wider", "exit 4"));
            let run = fast(&ask)?;
            assert_eq!(exits(&run)[3..], [("wider", Some(4))]);
            Ok(())
        }

        #[test]
        fn a_failing_rebuild_of_the_code_map_is_red() -> io::Result<()> {
            let dir = TestDir::new("kapel-fastjob", "map")?;
            let mut ask = repo_ask(&dir)?;
            // A folder cannot be replaced by the map; the other path leaves the clone.
            for (map, exit) in [("map.md", 0), (".git", 1), ("../map.md", 1)] {
                ask.code_map = Some(map.to_owned());
                let run = fast(&ask)?;
                assert_eq!(exits(&run)[3..], [("code reference", Some(exit))], "{map}");
                assert_eq!(run.red_output.is_some(), exit != 0, "{map}");
            }
            assert!(!dir.join("units/map.md").exists());
            Ok(())
        }

        #[test]
        fn a_busy_limiter_or_an_unknown_commit_is_no_result() -> io::Result<()> {
            let dir = TestDir::new("kapel-fastjob", "none")?;
            let mut ask = repo_ask(&dir)?;
            ask.limiter.prefix = ["sh", "-c", "exit 78"].map(str::to_owned).to_vec();
            for (commit, busy) in [("HEAD", true), ("no-such-commit", false)] {
                ask.commit = commit.to_owned();
                let run = fast(&ask)?;
                assert_eq!(run.gate.outcome(), RunOutcome::NoResult, "{commit}");
                assert_eq!((run.limiter_busy, run.red_output), (busy, None), "{commit}");
            }
            Ok(())
        }
    }
}
