//! The list commands of the mutants, run in a clone, and the mutants selected from their lines (R-056).

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use kapel_code::mutants::{Candidate, LineRef, changed_lines, select};
use kapel_project::fastchecks::Mutants;
use kapel_runs::local::{Limiter, Step, run_gate_report};
use kapel_runs::sandbox::{BuildDir, Sandbox};
use kapel_wire::unitdiff::read_unit_diff;

use crate::gatejob::beside;

/// Where the list printed by a command is kept, inside the clone.
const OUTPUT: &str = ".kapel-mutants-output";

/// What a mutant command is run with.
#[derive(Debug, Clone)]
pub struct ListAsk {
    pub project: String,
    pub limiter: Limiter,
    /// In seconds.
    pub timeout: u64,
}

/// The sandbox of a mutant command of this project.
pub fn sandbox(ask: &ListAsk) -> Sandbox {
    Sandbox {
        project: Some(ask.project.clone()),
        ..crate::wingate::sandbox()
    }
}

/// The error of a command that did not run because the limiter was busy (R-072).
pub const BUSY: &str = "the limiter is busy";

/// The start of the error of a command that named the tools it missed, then the names.
pub const MISSING: &str = "missing tool: ";

/// The tools named by an error that starts with [`MISSING`]; none for any other error.
pub fn missing_tools_of(error: &str) -> Vec<String> {
    error
        .strip_prefix(MISSING)
        .map(|names| names.split(", ").map(str::to_owned).collect())
        .unwrap_or_default()
}

/// The exit code of a command that ran; one that did not run is an error with its reason,
/// [`BUSY`] when the limiter was too busy, [`MISSING`] and the names when a tool was missing.
pub fn exit_of(ask: &ListAsk, folder: &Path, run: String, sandbox: &Sandbox) -> Result<i32, String> {
    let step = Step {
        name: "mutants".to_owned(),
        run,
        heavy: true,
        timeout_secs: ask.timeout,
    };
    let reports = beside(folder, "mutant-reports");
    let mut with_reports = sandbox.clone();
    // Only a cargo project has a build folder of its own already; any other gets one for reports.
    let own = sandbox.build.is_none() && !folder.join("Cargo.toml").exists();
    if own {
        fs::create_dir_all(&reports).map_err(|error| format!("{reports:?}: {error}"))?;
        with_reports.build = Some(BuildDir {
            var: "KAPEL_BUILD".to_owned(),
            path: reports.clone(),
        });
    }
    let report = run_gate_report(folder, &[step], &ask.limiter, &with_reports);
    if own {
        drop(fs::remove_dir_all(&reports));
    }
    if report.limiter_busy {
        return Err(BUSY.to_owned());
    }
    let did_not_run = "a mutant command did not run";
    if !report.missing_tools.is_empty() {
        return Err(format!("{MISSING}{}", report.missing_tools.join(", ")));
    }
    if let Some(first) = report.unstarted.first() {
        return Err(format!("{did_not_run}: {}", first.text));
    }
    if let Some(crashed) = report.crashed.first() {
        return Err(format!("{did_not_run}: crashed with exit {}", crashed.exit));
    }
    report.gate.steps.first().and_then(|step| step.exit).ok_or_else(|| {
        format!("{did_not_run}: no exit (a timeout, a stop, or a missing tool that did not name itself)")
    })
}

/// Every non-blank line that a green `command` prints in the clone `folder`, read by `parse`.
pub fn listed<T, C: FromIterator<T>>(
    ask: &ListAsk,
    folder: &Path,
    command: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> Result<C, String> {
    let output = folder.join(OUTPUT);
    // A file by this name, even a link, must not pass for the answer, nor lead outside.
    if fs::remove_file(&output).is_err() && output.symlink_metadata().is_ok() {
        return Err(format!("{OUTPUT} cannot be removed"));
    }
    let run = format!("{{ {command}\n}} > {OUTPUT}");
    let exit = exit_of(ask, folder, run, &sandbox(ask))?;
    let regular = output.symlink_metadata().is_ok_and(|found| found.is_file());
    if exit != 0 || !regular {
        return Err(format!("{command:?} gave no list, exit {exit}"));
    }
    let text = fs::read_to_string(&output).map_err(|error| error.to_string())?;
    let lines = text.lines().filter(|line| !line.trim().is_empty());
    lines
        .map(|line| parse(line).ok_or_else(|| format!("bad line {line:?} of {command:?}")))
        .collect()
}

/// A `path:line` as a mutant command prints it.
pub fn line_ref(text: &str) -> Option<LineRef> {
    let (path, line) = text.rsplit_once(':')?;
    let line = line.trim().parse().ok()?;
    let path = path.to_owned();
    Some(LineRef { path, line })
}

/// A `path:line:change` as the candidates command prints it; the change may hold colons.
fn candidate(text: &str) -> Option<Candidate> {
    let (path, rest) = text.split_once(':')?;
    let (line, change) = rest.split_once(':')?;
    let at = line_ref(&format!("{path}:{line}"))?;
    let change = change.to_owned();
    (!change.trim().is_empty()).then_some(Candidate { at, change })
}

/// A selected mutant and the text of the changed line it mutates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selected {
    pub mutant: Candidate,
    pub text: String,
}

/// The mutants of `commit` since `base`: on its changed lines that the coverage command of the
/// clone `folder` lists, at most one per line. The clone has `commit` checked out.
pub fn selected(
    ask: &ListAsk,
    folder: &Path,
    base: &str,
    commit: &str,
    commands: &Mutants,
) -> Result<Vec<Selected>, String> {
    // The diff is read first: the project's commands run in the clone and may change it.
    let (_, diff) = read_unit_diff(folder, base, commit).map_err(|error| error.to_string())?;
    let changed = changed_lines(&diff);
    let covered: BTreeSet<LineRef> = listed(ask, folder, &commands.coverage, line_ref)?;
    let candidates: Vec<Candidate> = listed(ask, folder, &commands.candidates, candidate)?;
    let chosen = select(&changed, &covered, &candidates).into_iter();
    let with_text = chosen.filter_map(|mutant| {
        let text = changed.get(&mutant.at)?.clone();
        Some(Selected { mutant, text })
    });
    Ok(with_text.collect())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::remoteclone::core_git;
    use crate::testdir::TestDir;

    fn ask() -> ListAsk {
        ListAsk {
            project: "demo".to_owned(),
            limiter: Limiter::default(),
            timeout: 30,
        }
    }

    fn read(folder: &Path, command: &str) -> Result<Vec<LineRef>, String> {
        listed(&ask(), folder, command, line_ref)
    }

    /// Writes `text` to the file `x` and commits it; gives the new commit.
    fn commit(repo: &Path, text: &str) -> Result<String, String> {
        fs::write(repo.join("x"), text).map_err(|error| error.to_string())?;
        let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
        let unsigned = ["-c", "commit.gpgsign=false", "commit", "-q", "-m", "c"];
        core_git(repo, &["add", "x"])?;
        core_git(repo, &[&identity[..], &unsigned].concat())?;
        let tip = core_git(repo, &["rev-parse", "HEAD"])?;
        Ok(String::from_utf8_lossy(&tip).trim().to_owned())
    }

    #[test]
    fn ten_changed_lines_of_which_six_are_covered_give_six_mutants() -> Result<(), String> {
        let repo = TestDir::new("kapel-mutantlist", "selected").map_err(|error| error.to_string())?;
        core_git(&repo, &["init", "-q"])?;
        let old = "old 1\nold 2\n";
        let base = commit(&repo, old)?;
        let added: String = (3..=12).map(|n| format!("new {n}\n")).collect();
        let tip = commit(&repo, &format!("{old}{added}"))?;
        // Lines 1 and 2 are covered but unchanged.
        let mut commands = Mutants {
            coverage: "printf 'x:%s\\n' 1 2 3 4 6 8 10 12".to_owned(),
            candidates: "for n in $(seq 12); do echo \"x:$n:b\"; echo \"x:$n:a::c\"; done".to_owned(),
            run: "true".to_owned(),
            timeout: 30,
        };
        let expected = [3, 4, 6, 8, 10, 12].map(|line| Selected {
            mutant: Candidate {
                at: LineRef {
                    path: "x".to_owned(),
                    line,
                },
                change: "a::c".to_owned(),
            },
            text: format!("new {line}"),
        });
        let found = selected(&ask(), &repo, &base, &tip, &commands)?;
        assert_eq!(found, expected);
        commands.candidates = "echo x:3".to_owned();
        let bad = selected(&ask(), &repo, &base, &tip, &commands);
        assert!(
            bad.as_ref().is_err_and(|found| found.contains("bad line \"x:3\"")),
            "{bad:?}"
        );
        Ok(())
    }

    #[test]
    fn a_list_is_read_and_never_taken_from_the_clone() -> std::io::Result<()> {
        let dir = TestDir::new("kapel-mutantlist", "read")?;
        fs::write(dir.join(OUTPUT), "planted:9\n")?;
        let at = |path: &str, line| LineRef {
            path: path.to_owned(),
            line,
        };
        let list = read(&dir, "printf 'x:1\\n\\n  \\na:b:2\\n'");
        assert_eq!(list, Ok(vec![at("x", 1), at("a:b", 2)]));
        Ok(())
    }

    #[test]
    fn a_failing_command_and_a_bad_line_are_errors() -> std::io::Result<()> {
        let dir = TestDir::new("kapel-mutantlist", "errors")?;
        for (command, error) in [
            ("echo x:1; exit 3", "gave no list, exit 3"),
            ("no-such-command", "did not run"),
            ("echo x:1; echo x:one", "bad line \"x:one\""),
        ] {
            let list = read(&dir, command);
            assert!(list.as_ref().is_err_and(|found| found.contains(error)), "{list:?}");
        }
        Ok(())
    }

    #[test]
    fn a_command_that_did_not_run_gives_its_reason_and_missing_tool() -> std::io::Result<()> {
        let dir = TestDir::new("kapel-mutantlist", "missing")?;
        let named = "echo missing-tool: coverage >> \"$KAPEL_TOOL_REPORT\"; exit 69";
        let run = |command: &str| exit_of(&ask(), &dir, command.to_owned(), &sandbox(&ask()));
        let error = run(named).err().unwrap_or_default();
        assert_eq!(error, format!("{MISSING}coverage"));
        assert_eq!(missing_tools_of(&error), ["coverage"]);
        let silent = run("exit 69");
        let start = "a mutant command did not run: no exit";
        assert!(
            silent.as_ref().is_err_and(|found| found.starts_with(start)),
            "{silent:?}"
        );
        assert!(missing_tools_of(BUSY).is_empty());
        Ok(())
    }

    #[test]
    fn a_cargo_clone_gets_no_folder_of_reports() -> std::io::Result<()> {
        let dir = TestDir::new("kapel-mutantlist", "cargo")?;
        fs::write(dir.join("Cargo.toml"), "[workspace]\n")?;
        let command = "test ! -e \"$(pwd).mutant-reports\"";
        let exit = exit_of(&ask(), &dir, command.to_owned(), &sandbox(&ask()));
        assert_eq!(exit, Ok(0));
        Ok(())
    }
}
