//! Runs the project's test selection on a change and names the test step to run (R-053).

use std::fs;
use std::path::Path;
use std::process::Command;

use kapel_device::sshline::quote_sh;
use kapel_gate::selection::{Selection, TestSet, fast_test_set};
use kapel_project::localproject::GateStep;
use kapel_runs::local::{Limiter, Step, run_gate_in};
use kapel_runs::sandbox::Sandbox;

/// Where the output of the select command is kept, inside the clone: all a step can write to
/// that outlives it.
const OUTPUT: &str = ".kapel-select-output";

/// Runs `select` in `clone`, sandboxed like a gate step, with the files changed in
/// `base..commit` as its arguments. Whatever keeps its answer from being read is `Failed`.
pub fn select_tests(
    clone: &Path,
    base: &str,
    commit: &str,
    select: &GateStep,
    limiter: &Limiter,
    sandbox: &Sandbox,
) -> Selection {
    let Some(files) = changed_files(clone, base, commit) else {
        return Selection::Failed;
    };
    let output = clone.join(OUTPUT);
    // A file of the commit by this name, even a link, must not pass for the answer.
    if fs::remove_file(&output).is_err() && output.symlink_metadata().is_ok() {
        return Selection::Failed;
    }
    let mut step = with_words(select, &files);
    step.run = format!("{{ {}\n}} > {OUTPUT}", step.run);
    let gate = run_gate_in(clone, &[step], limiter, sandbox);
    let green = gate.steps.first().is_some_and(|step| step.exit == Some(0));
    // The command may leave a link, which here, outside the sandbox, could lead anywhere.
    let regular = output.symlink_metadata().is_ok_and(|found| found.is_file());
    let text = (green && regular).then(|| fs::read_to_string(&output).ok()).flatten();
    // A left-over output does no harm: the next run removes it first.
    drop(fs::remove_file(&output));
    let Some(text) = text else {
        return Selection::Failed;
    };
    let lines: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    if lines.is_empty() {
        Selection::Empty
    } else if lines.iter().any(|line| line == "uncertain") {
        Selection::Uncertain
    } else {
        Selection::Chosen(lines)
    }
}

/// The step that runs the tests: `selected` with the chosen names, else `wider`.
pub fn test_step(selection: &Selection, selected: &GateStep, wider: &GateStep) -> Step {
    match fast_test_set(selection) {
        TestSet::Selected(tests) => with_words(selected, &tests),
        TestSet::Wider => with_words(wider, &[]),
    }
}

/// `step` as a runner's step, with `words` quoted after its command.
fn with_words(step: &GateStep, words: &[String]) -> Step {
    // A line end left after the command would turn the words into a command of their own.
    let mut run = step.run.trim_end().to_owned();
    for word in words {
        run.push(' ');
        run.push_str(&quote_sh(word));
    }
    Step {
        name: step.name.clone(),
        run,
        heavy: step.heavy,
        timeout_secs: step.timeout,
    }
}

/// The paths that differ between `base` and `commit`; `None` if git cannot tell them.
fn changed_files(clone: &Path, base: &str, commit: &str) -> Option<Vec<String>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(clone)
        // Plumbing: no diff settings of the clone apply, and binary files are listed too.
        .args(["diff-tree", "-r", "-z", "--name-only", "--no-renames"])
        .args(["--end-of-options", base, commit, "--"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    Some(text.split_terminator('\0').map(str::to_owned).collect())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use std::error::Error;

    fn git(repo: &Path, args: &[&str]) -> Result<(), Box<dyn Error>> {
        let output = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
            .args(args)
            .output()?;
        assert!(output.status.success(), "git {args:?}");
        Ok(())
    }

    fn step(run: &str) -> GateStep {
        GateStep {
            name: run.to_owned(),
            run: run.to_owned(),
            list: None,
            heavy: false,
            windows: false,
            timeout: 30,
        }
    }

    /// The selection of `run` on a commit that adds the file `b c's`.
    fn selection(label: &str, run: &str) -> Result<Selection, Box<dyn Error>> {
        let repo = TestDir::new("kapel-fastselect", label)?;
        git(&repo, &["init", "-q"])?;
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "base"])?;
        fs::write(repo.join("b c's"), "\0")?;
        git(&repo, &["add", "."])?;
        git(&repo, &["commit", "-q", "-m", "change"])?;
        let limiter = Limiter::default();
        let got = select_tests(&repo, "HEAD~1", "HEAD", &step(run), &limiter, &Sandbox::default());
        assert!(!repo.join(OUTPUT).exists());
        Ok(got)
    }

    #[test]
    fn empty_failed_uncertain_give_the_wider_command() -> Result<(), Box<dyn Error>> {
        for (label, run, expected) in [
            ("empty", "true #", Selection::Empty),
            ("failed", "echo a; exit 3 #", Selection::Failed),
            (
                "link",
                "rm .kapel-select-output; ln -s /etc/hosts .kapel-select-output #",
                Selection::Failed,
            ),
            ("uncertain", "printf 'a\\nuncertain\\n' #\n", Selection::Uncertain),
        ] {
            let got = selection(label, run)?;
            assert_eq!(got, expected, "{label}");
            let step = test_step(&got, &step("selected"), &step("wider"));
            assert_eq!(step.run, "wider", "{label}");
        }
        Ok(())
    }

    #[test]
    fn chosen_gives_the_selected_command_with_quoted_names() -> Result<(), Box<dyn Error>> {
        // The command prints its arguments, so the names are the changed files.
        let got = selection("chosen", "printf '%s\\n'\n")?;
        assert_eq!(got, Selection::Chosen(vec!["b c's".to_owned()]));
        let step = test_step(&got, &step("selected\n"), &step("wider"));
        assert_eq!(step.run, r"selected 'b c'\''s'");
        Ok(())
    }
}
