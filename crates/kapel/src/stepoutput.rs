//! One gate step run in a clone, with the end of its output (R-050, R-052).

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use kapel_runs::local::{Limiter, Step, run_gate_report};
use kapel_runs::sandbox::Sandbox;

/// Where the output of a step is kept, inside the clone.
const OUTPUT: &str = ".kapel-step-output";

/// How much of the end of a step's output is handed back.
const OUTPUT_BYTES: u64 = 16 * 1024;

/// How one step ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepOutput {
    /// None means no result.
    pub exit: Option<i32>,
    pub limiter_busy: bool,
    /// The end of stdout and stderr together; none if there is no regular file to read.
    pub output: Option<String>,
}

/// Runs one step in the clone `folder`, inside the sandbox and, if heavy, through the limiter.
pub fn run_step(folder: &Path, mut step: Step, limiter: &Limiter, sandbox: &Sandbox) -> StepOutput {
    let output = folder.join(OUTPUT);
    // A file by this name, even a link, must not pass for the output.
    if fs::remove_file(&output).is_err() && output.symlink_metadata().is_ok() {
        return StepOutput {
            exit: None,
            limiter_busy: false,
            output: None,
        };
    }
    step.run = format!("{{ {}\n}} > {OUTPUT} 2>&1", step.run);
    let run = run_gate_report(folder, &[step], limiter, sandbox);
    let text = tail(&output, OUTPUT_BYTES).ok();
    // A left-over output does no harm: the next step removes it first.
    drop(fs::remove_file(&output));
    StepOutput {
        exit: run.gate.steps.first().and_then(|step| step.exit),
        limiter_busy: run.limiter_busy,
        output: text,
    }
}

/// How much of the end of a judged output is held (R-112).
pub(crate) const JUDGED_BYTES: u64 = 1024 * 1024;

/// The end of a judged output; when it is cut, only whole lines are handed back.
pub(crate) fn judged_tail(path: &Path) -> io::Result<String> {
    // One byte more shows whether the limit falls at the start of a line.
    let mut text = tail(path, JUDGED_BYTES + 1)?;
    if path.symlink_metadata()?.len() > JUDGED_BYTES {
        let whole = text.find('\n').map_or(text.len(), |end| end + 1);
        text.drain(..whole);
    }
    Ok(text)
}

/// The last `limit` bytes of a regular file; a link could lead out of the sandbox.
pub(crate) fn tail(path: &Path, limit: u64) -> io::Result<String> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(limit)))?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn run(folder: &Path, script: &str, limiter: &Limiter) -> StepOutput {
        let step = Step {
            name: "step".to_owned(),
            run: script.to_owned(),
            heavy: true,
            timeout_secs: 30,
        };
        run_step(folder, step, limiter, &Sandbox::default())
    }

    fn ended(exit: Option<i32>, output: Option<&str>) -> StepOutput {
        StepOutput {
            exit,
            limiter_busy: false,
            output: output.map(str::to_owned),
        }
    }

    #[test]
    fn a_step_gives_its_exit_code_and_both_streams_and_leaves_no_file() -> io::Result<()> {
        let dir = TestDir::new("kapel-stepoutput", "streams")?;
        let red = run(&dir, "echo out; echo err >&2; exit 3", &Limiter::default());
        assert_eq!(red, ended(Some(3), Some("out\nerr\n")));
        assert!(dir.join(OUTPUT).symlink_metadata().is_err());
        Ok(())
    }

    #[test]
    fn only_the_end_of_a_long_output_is_kept() -> io::Result<()> {
        let dir = TestDir::new("kapel-stepoutput", "long")?;
        let long = run(&dir, "printf '%020000d' 0; echo end", &Limiter::default());
        let text = long.output.unwrap_or_default();
        assert_eq!(text.len() as u64, OUTPUT_BYTES);
        assert!(text.ends_with("0end\n"));
        Ok(())
    }

    #[test]
    fn a_judged_output_is_its_last_megabyte_without_a_cut_line() -> io::Result<()> {
        let dir = TestDir::new("kapel-stepoutput", "judged")?;
        let path = dir.join("log");
        let fill = |bytes: u64| "x".repeat(bytes as usize);
        // The limit falls inside the first line, then just before a whole line.
        let rest = fill(JUDGED_BYTES - 8);
        fs::write(&path, format!("first line\nlast\n{rest}"))?;
        assert_eq!(judged_tail(&path)?, format!("last\n{rest}"));
        let rest = fill(JUDGED_BYTES - 6);
        fs::write(&path, format!("old\nwhole\n{rest}"))?;
        assert_eq!(judged_tail(&path)?, format!("whole\n{rest}"));
        fs::write(&path, "short\n")?;
        assert_eq!(judged_tail(&path)?, "short\n");
        Ok(())
    }

    #[test]
    fn a_link_at_the_output_name_is_removed_or_not_read() -> io::Result<()> {
        let dir = TestDir::new("kapel-stepoutput", "link")?;
        let other = dir.join("other");
        fs::write(&other, "kept")?;
        std::os::unix::fs::symlink(&other, dir.join(OUTPUT))?;
        let stale = run(&dir, "echo new", &Limiter::default());
        assert_eq!(stale, ended(Some(0), Some("new\n")));
        assert_eq!(fs::read_to_string(&other)?, "kept");
        let swapped = run(&dir, &format!("ln -sf other {OUTPUT}"), &Limiter::default());
        assert_eq!(swapped, ended(Some(0), None));
        assert!(dir.join(OUTPUT).symlink_metadata().is_err());
        Ok(())
    }

    #[test]
    fn a_name_that_cannot_be_removed_or_a_busy_limiter_is_no_result() -> io::Result<()> {
        let dir = TestDir::new("kapel-stepoutput", "none")?;
        let limiter = Limiter {
            prefix: ["sh", "-c", "exit 78"].map(str::to_owned).to_vec(),
            ..Limiter::default()
        };
        let busy = run(&dir, "true", &limiter);
        assert_eq!((busy.exit, busy.limiter_busy), (None, true));
        fs::create_dir(dir.join(OUTPUT))?;
        let blocked = run(&dir, "touch ran", &Limiter::default());
        assert_eq!(blocked, ended(None, None));
        assert!(!dir.join("ran").exists());
        Ok(())
    }
}
