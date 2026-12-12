//! The Skeleton step: build, linter and tests each run in the gate sandbox on a fresh clone of the main tip (R-110).

use crate::knownredstart::{ended_normally, failing_tests, note_failing_tests};
use crate::projectfiles::ProjectFiles;
pub use crate::skeletonrun::RedOutput;
use crate::skeletonrun::{failed_checks, run_alone};
use crate::unitdirs::main_tip;
use kapel_code::signsdata::parse_signs;
use kapel_env::class::ElementKind;
use kapel_journal::Recorded;
use kapel_model::outcome::RunOutcome;
use kapel_project::projectsystem::current_system;
use kapel_project::signcover::missing_test_signs;
use kapel_project::skeleton::{PartRun, Skeleton};
use kapel_runs::local::{Limiter, Step};
use kapel_wire::systemchecks::SystemCheck;
use kapel_wire::systemword::systems_from_journal;

/// Time limit of a part when skeleton.toml has no `timeout`.
const TIMEOUT_SECS: u64 = 600;

/// The skeleton, the ids that are not green, the notes, the red outputs, the commit and the output of the tests part
/// (green or red) of one run.
pub type SkeletonRun = (
    Skeleton,
    Vec<String>,
    Vec<String>,
    Vec<RedOutput>,
    String,
    Option<String>,
);

/// Runs the parts named in .kapel/template/skeleton.toml (keys build, linter, tests and timeout in seconds), each in
/// its own gate on a fresh clone of the tip of the main branch, so a red part does not hide the next ones. A blank
/// command stays a missing part. The outcomes are read from exit codes only (R-058). After the parts the `checks` of
/// the system run the same way (R-145); the ids of those not green are given with the skeleton, and so is
/// `signs:<language>` for each declared language that has no test signs among `signed` (R-146), and so is
/// `manifest:python` for a Python tip without pyproject.toml (R-158), asked only for a new project: an
/// `existing` project is never asked for a manifest (R-111). Last comes a note for each part or check that is
/// not green, with the end of its output, and then the whole output of a red linter and of each red check (R-112).
pub fn run_skeleton(
    files: &ProjectFiles,
    limiter: &Limiter,
    checks: &[SystemCheck],
    signed: &[String],
    existing: bool,
    missing: &mut Vec<String>,
) -> Result<SkeletonRun, String> {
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
    let mut notes = Vec::new();
    let mut linted = None;
    let mut tested = None;
    let mut part = |key: &str| -> Result<Option<PartRun>, String> {
        let command = table.get(key).map(|value| value.as_str());
        let command = command.map(|command| command.ok_or_else(|| named(format!("{key} must be a string"))));
        let command = command.transpose()?.filter(|command| !command.trim().is_empty());
        Ok(command.map(|command| {
            let (run, note, output, exit) = run_part(files, limiter, &tip, (key, command), timeout, missing);
            notes.extend(note);
            if key == "linter" {
                let red = output.filter(|_| run.outcome == Some(RunOutcome::Red));
                linted = red.map(|output| RedOutput { check: None, output });
            } else if key == "tests" {
                tested = output.filter(|log| ended_normally(command, exit, log));
            }
            run
        }))
    };
    let skeleton = Skeleton {
        build: part("build")?,
        linter: part("linter")?,
        tests: part("tests")?,
    };
    let (mut failed, checked) = failed_checks(files, limiter, &tip, timeout, checks, missing, &mut notes);
    failed.extend(
        missing_test_signs(&files.file.languages, signed)
            .into_iter()
            .map(|l| format!("signs:{l}")),
    );
    if !existing && lacks_python_manifest(files, &tip)? {
        failed.push("manifest:python (pyproject.toml is missing)".to_owned());
    }
    let other_red = |part: &Option<PartRun>| part.as_ref().is_none_or(|run| run.outcome != Some(RunOutcome::Green));
    let others_red = other_red(&skeleton.build) || other_red(&skeleton.linter) || !failed.is_empty();
    let tests_red = skeleton
        .tests
        .as_ref()
        .is_some_and(|run| run.outcome == Some(RunOutcome::Red));
    if let Some(log) = tested.as_deref().filter(|_| existing && others_red && tests_red) {
        note_failing_tests(&mut notes, &failing_tests(log));
    }
    let red = linted.into_iter().chain(checked).collect();
    Ok((skeleton, failed, notes, red, tip, tested))
}

/// Whether the project is a Python one, by its languages or a tracked .py file, and `tip` has no root manifest:
/// pyproject.toml. Without one static analysis and dependency checks would pass with nothing to analyse. Only a
/// new project is asked: an existing project is never asked for a manifest.
fn lacks_python_manifest(files: &ProjectFiles, tip: &str) -> Result<bool, String> {
    let mut git = std::process::Command::new("git");
    git.arg("-C")
        .arg(&files.repo)
        .args(["ls-tree", "-r", "-z", "--name-only", tip]);
    let output = git.output().map_err(|error| format!("cannot run git: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git ls-tree {tip} failed: {}", stderr.trim()));
    }
    let names = || output.stdout.split(|byte| *byte == 0);
    let declared = files.file.languages.iter().any(|l| l.eq_ignore_ascii_case("python"));
    let python = declared || names().any(|name| name.ends_with(b".py"));
    Ok(python && !names().any(|name| name == b"pyproject.toml"))
}

/// The languages of the enabled signs elements of the project's current system.
pub fn signed_languages(project: &str, events: &[Recorded]) -> Vec<String> {
    let store = systems_from_journal(events).ok();
    let entry = current_system(project, events).and_then(|name| store?.get(&name).cloned());
    let elements = entry
        .map(|entry| entry.system().package.elements.clone())
        .unwrap_or_default();
    let signs = elements.iter().filter(|e| e.kind == ElementKind::Signs && e.enabled);
    signs
        .filter_map(|e| parse_signs(&e.text).ok())
        .map(|signs| signs.language)
        .collect()
}

/// Words that make an environment or install packages, as a segment starts with them.
const ENV_MAKERS: [&str; 9] = [
    "-m venv",
    "virtualenv",
    "uv venv",
    "pip install",
    "pip3 install",
    "-m pip install",
    "uv sync",
    "npm install",
    "npm ci",
];

/// The first segment of `command` (split at ; & | and newlines) that makes an environment or installs packages.
fn env_maker(command: &str) -> Option<&str> {
    let segments = command.split([';', '&', '|', '\n']).map(str::trim);
    segments.into_iter().find(|s| ENV_MAKERS.iter().any(|m| s.contains(m)))
}

/// Runs the `(name, command)` as one heavy step of one gate on a fresh clone of `tip`.
fn run_part(
    files: &ProjectFiles,
    limiter: &Limiter,
    tip: &str,
    (name, command): (&str, &str),
    secs: u64,
    missing: &mut Vec<String>,
) -> (PartRun, Option<String>, Option<String>, Option<i32>) {
    if let Some(segment) = env_maker(command) {
        let note = format!(
            "{name}: red; refused `{segment}`: step commands run offline in the environment the program prepared, \
             so call the tools directly (for example `python -m pytest`) and never create an environment or install"
        );
        let run = PartRun {
            command: command.to_owned(),
            outcome: Some(RunOutcome::Red),
        };
        return (run, Some(note), None, None);
    }
    let step = Step {
        name: name.to_owned(),
        run: command.to_owned(),
        heavy: true,
        timeout_secs: secs,
    };
    let (outcome, note, output, exit) = run_alone(files, limiter, tip, format!("skeleton-{name}"), step, missing);
    let run = PartRun {
        command: command.to_owned(),
        outcome: Some(outcome),
    };
    (run, note, output, exit)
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
            let (skeleton, ..) = run_skeleton(
                &load_project(&dir.0)?,
                &Limiter::default(),
                &[],
                &[],
                false,
                &mut Vec::new(),
            )?;
            assert_eq!(skeleton.problems(), problems, "{commands:?}");
        }
        Ok(())
    }

    #[test]
    fn a_command_that_makes_an_environment_or_installs_is_red_and_runs_nothing() -> Outcome {
        let refused = [
            "python3 -m venv .venv && .venv/bin/pip install pytest",
            "touch ran\nuv sync",
            "true; npm ci",
            "pip3 install x | cat",
        ];
        for (index, command) in refused.into_iter().enumerate() {
            let dir = Dir::new(&format!("skeleton-env-{index}"))?;
            commit_skeleton(&dir.0, [command, "true", "true"])?;
            let (skeleton, _, notes, ..) = run_skeleton(
                &load_project(&dir.0)?,
                &Limiter::default(),
                &[],
                &[],
                false,
                &mut Vec::new(),
            )?;
            assert_eq!(
                skeleton.problems(),
                vec![SkeletonProblem::Red(Part::Build)],
                "{command}"
            );
            assert!(notes.iter().any(|n| n.contains("run offline")), "{notes:?}");
            assert!(!dir.0.join("ran").exists() && !dir.0.join(".venv").exists());
        }
        let plain = Dir::new("skeleton-env-plain")?;
        commit_skeleton(&plain.0, ["python -m pytest --version || true", "true", "true"])?;
        let files = load_project(&plain.0)?;
        let run = run_skeleton(&files, &Limiter::default(), &[], &[], false, &mut Vec::new())?;
        assert!(run.0.problems().is_empty());
        Ok(())
    }

    #[test]
    fn a_declared_language_without_signs_is_named_in_the_failed_ids() -> Outcome {
        let dir = Dir::new("skeleton-signs")?;
        std::fs::write(dir.0.join("pyproject.toml"), "")?;
        commit_skeleton(&dir.0, ["true", "true", "true"])?;
        let mut files = load_project(&dir.0)?;
        files.file.languages = vec!["python".into(), "Rust".into()];
        for (signed, expected) in [
            (vec!["RUST".to_owned()], vec!["signs:python"]),
            (vec!["Python".into(), "rust".into()], vec![]),
        ] {
            let (_, failed, ..) = run_skeleton(&files, &Limiter::default(), &[], &signed, false, &mut Vec::new())?;
            assert_eq!(failed, expected);
        }
        Ok(())
    }

    #[test]
    fn a_python_tip_without_pyproject_toml_is_named_in_the_failed_ids() -> Outcome {
        let refused = vec!["manifest:python (pyproject.toml is missing)"];
        // The declared language, the files of the tip, and the failed ids.
        let cases: [(&str, &[&str], Vec<&str>); 7] = [
            ("PyThon", &[], refused.clone()),
            ("PyThon", &["pyproject.toml"], vec![]),
            ("rust", &["tool.py"], refused.clone()),
            ("rust", &["tool.py", "pyproject.toml"], vec![]),
            // Only the manifest at the root counts.
            ("python", &["sub/pyproject.toml"], refused.clone()),
            // A New project is not satisfied by the older manifests.
            ("python", &["requirements.txt"], refused.clone()),
            ("python", &["setup.py"], refused),
        ];
        for (index, (language, tracked, expected)) in cases.into_iter().enumerate() {
            let dir = Dir::new(&format!("skeleton-manifest-{index}"))?;
            std::fs::create_dir_all(dir.0.join("sub"))?;
            for name in tracked {
                std::fs::write(dir.0.join(name), "")?;
            }
            commit_skeleton(&dir.0, ["true", "true", "true"])?;
            let mut files = load_project(&dir.0)?;
            files.file.languages = vec![language.to_owned()];
            let signed = [language.to_owned()];
            let (_, failed, ..) = run_skeleton(&files, &Limiter::default(), &[], &signed, false, &mut Vec::new())?;
            assert_eq!(failed, expected, "{language} {tracked:?}");
        }
        Ok(())
    }

    #[test]
    fn an_existing_project_is_never_asked_for_a_python_manifest() -> Outcome {
        // The tracked file of the tip, whether the project is existing, and whether a manifest is asked.
        let cases = [
            ("tool.py", true, false),
            ("requirements.txt", true, false),
            ("tool.py", false, true),
            ("requirements.txt", false, true),
        ];
        for (index, (name, existing, asked)) in cases.into_iter().enumerate() {
            let dir = Dir::new(&format!("skeleton-existing-{index}"))?;
            std::fs::write(dir.0.join(name), "")?;
            commit_skeleton(&dir.0, ["true", "true", "true"])?;
            let mut files = load_project(&dir.0)?;
            files.file.languages = vec!["python".to_owned()];
            let signed = ["python".to_owned()];
            let run = run_skeleton(&files, &Limiter::default(), &[], &signed, existing, &mut Vec::new())?;
            assert_eq!(run.1.is_empty(), !asked, "{name} {existing} {:?}", run.1);
        }
        Ok(())
    }

    #[test]
    fn the_whole_output_of_a_red_linter_and_of_each_red_check_is_handed_back() -> Outcome {
        let check = |id: &str, script: &str| SystemCheck {
            id: id.to_owned(),
            script: script.to_owned(),
        };
        let red = |id: Option<&str>, output: &str| RedOutput {
            check: id.map(str::to_owned),
            output: output.to_owned(),
        };
        // Longer than a note holds, so a cut output is told apart.
        let long: String = (1..=40).map(|n| format!("{n}\n")).collect();
        let dir = Dir::new("skeleton-red-output")?;
        commit_skeleton(&dir.0, ["echo build; exit 1", "seq 40; exit 1", "echo tests; exit 1"])?;
        let checks = [
            check("fine", "echo fine"),
            check("bad", "echo bad; exit 2"),
            check("tool", "echo 'missing-tool: sample' > \"$KAPEL_TOOL_REPORT\"; exit 1"),
        ];
        let files = load_project(&dir.0)?;
        let (_, failed, _, output, ..) =
            run_skeleton(&files, &Limiter::default(), &checks, &[], false, &mut Vec::new())?;
        assert_eq!(failed, ["bad", "tool"]);
        assert_eq!(output, [red(None, &long), red(Some("bad"), "bad\n")]);
        Ok(())
    }
}
