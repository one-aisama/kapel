//! The list commands of the mutants: run in a clone, their printed lines are read (R-056).

use std::fs;
use std::path::Path;

use kapel_code::mutants::LineRef;
use kapel_runs::local::{Limiter, Step, run_gate_report};
use kapel_runs::sandbox::Sandbox;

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

/// The exit code of a command that ran; one that did not run is an error.
pub fn exit_of(ask: &ListAsk, folder: &Path, run: String, sandbox: &Sandbox) -> Result<i32, String> {
    let step = Step {
        name: "mutants".to_owned(),
        run,
        heavy: true,
        timeout_secs: ask.timeout,
    };
    let report = run_gate_report(folder, &[step], &ask.limiter, sandbox);
    let exit = report.gate.steps.first().and_then(|step| step.exit);
    exit.filter(|_| report.crashed.is_empty())
        .ok_or_else(|| "a mutant command did not run".to_owned())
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

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn read(folder: &Path, command: &str) -> Result<Vec<LineRef>, String> {
        let ask = ListAsk {
            project: "demo".to_owned(),
            limiter: Limiter::default(),
            timeout: 30,
        };
        listed(&ask, folder, command, line_ref)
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
}
