//! The test names that the list command of a gate step prints (R-071).

#![allow(dead_code, reason = "the split of a suite into parts calls this in a later unit")]

use std::fs;
use std::path::Path;

use kapel_model::RunOutcome;
use kapel_project::localproject::GateStep;
use kapel_runs::local::{Limiter, Step, run_gate_report};
use kapel_runs::sandbox::Sandbox;

/// In the gate folder: what the list command printed.
const LIST: &str = ".kapel-suite.list";

/// Runs the list command of `step` in the gate folder `folder` as a gate of one step, inside the
/// sandbox and through the limiter, and reads the test names it printed, one per line. `busy` is
/// set when the limiter was busy, so the list command did not run.
pub(crate) fn test_names(
    step: &GateStep,
    folder: &Path,
    limiter: &Limiter,
    sandbox: &Sandbox,
    busy: &mut bool,
) -> Result<Vec<String>, String> {
    let command = step.list.as_deref().ok_or("the step has no list command")?;
    let file = folder.join(LIST);
    // What the commit brought under this name, even a link, must not be written or read.
    if fs::remove_file(&file).is_err() && file.symlink_metadata().is_ok() {
        return Err("the old list file cannot be removed".to_owned());
    }
    let list = Step {
        name: format!("{} list", step.name),
        run: format!("(\n{command}\n) > {LIST}"),
        heavy: true,
        timeout_secs: step.timeout,
    };
    let report = run_gate_report(folder, &[list], limiter, sandbox);
    *busy |= report.limiter_busy;
    let outcome = report.gate.outcome();
    if outcome != RunOutcome::Green {
        return Err(format!("the list command ended {outcome:?}"));
    }
    // The command may have put a link there, which could lead anywhere.
    if !file.symlink_metadata().is_ok_and(|found| found.is_file()) {
        return Err("the list is not a regular file".to_owned());
    }
    let text = fs::read_to_string(&file).map_err(|error| format!("the list cannot be read: {error}"))?;
    clean_names(&text)
}

/// The test names in the text a list command printed, one per line; a name the shell could read as
/// more than a word is refused, and so is a list with no name.
pub(crate) fn clean_names(text: &str) -> Result<Vec<String>, String> {
    let names: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    // The names go into a script, so nothing the shell reads as more than a word may pass.
    let plain = |c: char| c.is_ascii_alphanumeric() || "._:/-".contains(c);
    if let Some(odd) = names.iter().find(|name| !name.chars().all(plain)) {
        return Err(format!("refused test name {odd:?}"));
    }
    if names.is_empty() {
        return Err("the list gives no test name".to_owned());
    }
    Ok(names)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::io;

    use super::*;
    use crate::testdir::TestDir;

    fn names_of(list: &str, folder: &Path) -> Result<Vec<String>, String> {
        let step = GateStep {
            name: "test".to_owned(),
            run: "echo {tests}".to_owned(),
            list: Some(list.to_owned()),
            heavy: true,
            windows: false,
            timeout: 60,
        };
        test_names(&step, folder, &Limiter::default(), &Sandbox::default(), &mut false)
    }

    #[test]
    fn a_good_list_gives_its_names_and_a_link_at_the_file_is_not_followed() -> io::Result<()> {
        let folder = TestDir::new("kapel-suitelist", "good")?;
        let other = folder.join("other");
        fs::write(&other, "kept")?;
        std::os::unix::fs::symlink(&other, folder.join(LIST))?;
        let names = names_of("printf 'a::x\\n\\nb/y\\nc-z.1_\\n'", &folder);
        assert_eq!(names, Ok(["a::x", "b/y", "c-z.1_"].map(str::to_owned).to_vec()));
        assert_eq!(fs::read_to_string(&other)?, "kept");
        Ok(())
    }

    #[test]
    fn a_failing_an_empty_and_a_refused_list_are_errors() -> io::Result<()> {
        let folder = TestDir::new("kapel-suitelist", "bad")?;
        let swapped = format!("echo a > other; ln -sf other {LIST}");
        for (list, why) in [
            ("echo a; false", "the list command ended"),
            ("true", "no test name"),
            ("echo 'a;b'", "refused test name"),
            ("echo 'a b'", "refused test name"),
            (swapped.as_str(), "not a regular file"),
        ] {
            let error = names_of(list, &folder).err().unwrap_or_default();
            assert!(error.contains(why), "{list}: {error}");
        }
        Ok(())
    }
}
