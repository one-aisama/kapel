//! The Skeleton step: build, linter and tests each run in the gate sandbox on a fresh clone of the main tip (R-110).

use crate::gatejob::spawn_gate;
use crate::projectfiles::ProjectFiles;
use crate::unitdirs::main_tip;
use kapel_gate::steps::outcome_of;
use kapel_project::skeleton::{PartRun, Skeleton};
use kapel_runs::local::{Limiter, Step};

/// Time limit of a part when skeleton.toml has no `timeout`.
const TIMEOUT_SECS: u64 = 600;

/// Runs the parts named in .kapel/template/skeleton.toml (keys build, linter, tests and timeout in seconds), each in
/// its own gate on a fresh clone of the tip of the main branch, so a red part does not hide the next ones. A blank
/// command stays a missing part. The outcomes are read from exit codes only (R-058).
pub fn run_skeleton(files: &ProjectFiles, limiter: &Limiter) -> Result<Skeleton, String> {
    let path = files.repo.join(".kapel/template/skeleton.toml");
    let named = |error: String| format!("{}: {error}", path.display());
    let text = std::fs::read_to_string(&path).map_err(|error| named(error.to_string()))?;
    let table = toml::from_str::<toml::Table>(&text).map_err(|error| named(error.to_string()))?;
    let timeout = match table.get("timeout") {
        None => Some(TIMEOUT_SECS),
        Some(value) => value.as_integer().and_then(|secs| u64::try_from(secs).ok()),
    };
    let timeout = timeout.ok_or_else(|| named("timeout must be a number of seconds".to_owned()))?;
    let branch = &files.file.main_branch;
    let tip = main_tip(&files.repo, branch).ok_or_else(|| format!("no tip of branch {branch}"))?;
    let part = |key: &str| -> Result<Option<PartRun>, String> {
        let command = table.get(key).map(|value| value.as_str());
        let command = command.map(|command| command.ok_or_else(|| named(format!("{key} must be a string"))));
        let command = command.transpose()?.filter(|command| !command.trim().is_empty());
        Ok(command.map(|command| run_part(files, limiter, &tip, (key, command), timeout)))
    };
    Ok(Skeleton {
        build: part("build")?,
        linter: part("linter")?,
        tests: part("tests")?,
    })
}

/// Runs the `(name, command)` as one heavy step of one gate on a fresh clone of `tip`; no exit code is no result.
fn run_part(files: &ProjectFiles, limiter: &Limiter, tip: &str, (name, command): (&str, &str), secs: u64) -> PartRun {
    let step = Step {
        name: name.to_owned(),
        run: command.to_owned(),
        heavy: true,
        timeout_secs: secs,
    };
    let (repo, units) = (files.repo.clone(), files.units.clone());
    let unit = format!("skeleton-{name}");
    let thread = spawn_gate(
        repo,
        units,
        unit,
        tip.to_owned(),
        vec![step],
        limiter.clone(),
        files.file.name.clone(),
        Default::default(),
    );
    let exit = thread
        .join()
        .ok()
        .and_then(|run| run.gate.steps.first().and_then(|step| step.exit));
    PartRun {
        command: command.to_owned(),
        outcome: Some(outcome_of(exit)),
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod tests {
    use super::*;
    use crate::projectfiles::load_project;
    use crate::wire_steps::tests::Dir;
    use kapel_project::skeleton::{Part, SkeletonProblem};
    use std::path::Path;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// Writes skeleton.toml with the three commands and a time limit, and commits the folder as the tip of main.
    pub(crate) fn commit_skeleton(root: &Path, commands: [&str; 3]) -> Outcome {
        let [build, linter, tests] = commands;
        let text = format!("build = {build:?}\nlinter = {linter:?}\ntests = {tests:?}\ntimeout = 30");
        std::fs::write(root.join(".kapel/template/skeleton.toml"), text)?;
        let steps: [&[&str]; 3] = [
            &["init", "-q", "-b", "main"],
            &["add", "-A"],
            &["commit", "-q", "-m", "tip"],
        ];
        for args in steps {
            let mut git = std::process::Command::new("git");
            git.arg("-C")
                .arg(root)
                .args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"]);
            git.args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
                .args(args);
            assert!(git.status()?.success(), "git {args:?}");
        }
        Ok(())
    }

    #[test]
    fn each_part_runs_on_its_own_clone_and_a_red_part_does_not_hide_the_next() -> Outcome {
        let (red, blank) = (SkeletonProblem::Red, SkeletonProblem::Missing);
        // The commands, and the problems of the skeleton they give.
        let cases = [
            // Fresh clones: the file of the build is not seen by the linter.
            (["touch built && test -f plan.toml", "test ! -e built", "true"], vec![]),
            (["true", "exit 3", "true"], vec![red(Part::Linter)]),
            (["exit 1", "true", "exit 2"], vec![red(Part::Build), red(Part::Tests)]),
            (["true", " \n", "true"], vec![blank(Part::Linter)]),
        ];
        for (index, (commands, problems)) in cases.into_iter().enumerate() {
            let dir = Dir::new(&format!("skeleton-{index}"))?;
            commit_skeleton(&dir.0, commands)?;
            let skeleton = run_skeleton(&load_project(&dir.0)?, &Limiter::default())?;
            assert_eq!(skeleton.problems(), problems, "{commands:?}");
        }
        Ok(())
    }
}
