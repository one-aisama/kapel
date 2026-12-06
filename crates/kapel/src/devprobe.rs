//! The probe of this device itself: its system, memory and processor (R-061, R-062).

use crate::devcheck::run_within;
use crate::localos::local_os;
use kapel_device::probe::{Probed, parse_probe, probe_plan};
use std::process::Command;
use std::time::{Duration, Instant};

/// Readable lines of each step: they stand in for the other steps while one output is checked.
const STAND_INS: [(&str, &str); 3] = [
    ("os", "os=linux\nos_version=0\n"),
    ("memory", "memory_mib=0\n"),
    ("cpu", "cores=0\ncpu_model=0\n"),
];

/// A step in `cmd`, the shell the Windows plan is written for; the line goes as it is, with its own quotes.
#[cfg(windows)]
fn shell(line: &str) -> Command {
    let mut shell = Command::new("cmd");
    std::os::windows::process::CommandExt::raw_arg(shell.arg("/C"), line);
    shell
}

/// A step in `sh`.
#[cfg(not(windows))]
fn shell(line: &str) -> Command {
    let mut shell = Command::new("sh");
    shell.args(["-c", line]);
    shell
}

/// Runs the probe plan of this system, each step within the limit; programs are not asked.
pub fn probe_this_device(limit: Duration) -> Result<Probed, String> {
    let steps = probe_plan(local_os(), &[]).map_err(|e| format!("device probe, step plan: {e:?}"))?;
    let mut printed = String::new();
    for step in steps.iter().filter(|s| s.key != "claude_version") {
        let failed = |why: String| format!("device probe, step {}: {why}", step.key);
        let started = Instant::now();
        let output = run_within(&mut shell(&step.command), limit);
        // A step may end between two looks at it, so the time it took is checked as well.
        if started.elapsed() >= limit {
            return Err(failed("ran over the time limit".to_string()));
        }
        let [stdout, _] = output.ok_or_else(|| failed("did not succeed".to_string()))?;
        let text = format!("{}\n", String::from_utf8_lossy(&stdout));
        let others: String = STAND_INS
            .iter()
            .filter(|(key, _)| *key != step.key)
            .map(|(_, lines)| *lines)
            .collect();
        parse_probe(&format!("{text}{others}")).map_err(|e| failed(format!("unreadable output: {e:?}")))?;
        printed.push_str(&text);
    }
    parse_probe(&printed).map_err(|e| format!("device probe, all steps: {e:?}"))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn this_machine_shows_memory_and_cores() -> Result<(), String> {
        let probed = probe_this_device(Duration::from_secs(30))?;
        assert!(probed.memory_mib > 0 && probed.cores > 0, "{probed:?}");
        assert!(probed.programs.is_empty() && probed.claude_version.is_none());
        Ok(())
    }

    #[test]
    fn a_limit_of_zero_is_an_error() {
        let refusal = probe_this_device(Duration::ZERO);
        let expected = "device probe, step os: ran over the time limit";
        assert_eq!(refusal, Err(expected.to_string()));
    }
}
