//! The probe of a device over ssh: detects its system and runs the probe plan (R-061, R-062, R-133).

use std::fmt;
use std::time::Duration;

use crate::card::Os;
use crate::probe::{ProbeError, ProbeStep, Probed, parse_probe, probe_plan};
use crate::ssh::SshTarget;
use crate::sshchild::SshRunError;
use crate::sshline::linux_script;
use crate::sshrun::{SshOutput, run};

/// The programs asked for; the plan adds claude itself.
const PROBED: [&str; 4] = ["git", "bwrap", "socat", "cargo"];

/// Why a probe over ssh gave no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshProbeError {
    /// ssh gave no result.
    Ssh(SshRunError),
    /// The device answered neither as Linux nor as Windows.
    UnknownSystem,
    /// A step of the plan ended with a non-zero exit code.
    Step { key: String, code: i32 },
    /// What the device printed could not be read.
    Parse(ProbeError),
    /// The probe plan could not be made.
    Plan(ProbeError),
}

impl fmt::Display for SshProbeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ssh(error) => error.fmt(f),
            Self::UnknownSystem => f.write_str("the system of the device is unknown"),
            Self::Step { key, code } => write!(f, "the probe step {key} ended with code {code}"),
            Self::Parse(error) => write!(f, "the probe output could not be read: {error:?}"),
            Self::Plan(error) => write!(f, "no probe plan: {error:?}"),
        }
    }
}

impl std::error::Error for SshProbeError {}

/// Runs one step of the plan: in sh on Linux, as it is on Windows.
fn run_step(target: &SshTarget, os: Os, step: &ProbeStep, limit: Duration) -> Result<SshOutput, SshProbeError> {
    let command = match os {
        Os::Windows => step.command.clone(),
        Os::Linux | Os::Macos => linux_script(&step.command),
    };
    run(target, &command, b"", limit).map_err(SshProbeError::Ssh)
}

/// The first of Linux and Windows whose "os" step ends well and names that system.
fn detect(target: &SshTarget, limit: Duration) -> Result<Os, SshProbeError> {
    for (os, line) in [(Os::Linux, "os=linux"), (Os::Windows, "os=windows")] {
        let plan = probe_plan(os, &[]).map_err(SshProbeError::Plan)?;
        let Some(step) = plan.iter().find(|step| step.key == "os") else {
            break;
        };
        let output = run_step(target, os, step, limit)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        if output.code == 0 && stdout.lines().any(|found| found.trim() == line) {
            return Ok(os);
        }
    }
    Err(SshProbeError::UnknownSystem)
}

/// Probes the device of `target`; every command gets at most `limit_per_step`.
pub fn probe_over_ssh(target: &SshTarget, limit_per_step: Duration) -> Result<Probed, SshProbeError> {
    let os = detect(target, limit_per_step)?;
    let programs = PROBED.map(String::from);
    let mut printed = Vec::new();
    for step in probe_plan(os, &programs).map_err(SshProbeError::Plan)? {
        let output = run_step(target, os, &step, limit_per_step)?;
        if output.code != 0 {
            return Err(SshProbeError::Step {
                key: step.key,
                code: output.code,
            });
        }
        printed.push(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    parse_probe(&printed.join("\n")).map_err(SshProbeError::Parse)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    /// A stand-in ssh: `body` runs with the last argument, the remote command, in `$last`.
    struct FakeSsh(PathBuf);

    impl FakeSsh {
        fn new(name: &str, body: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("kapel-sshprobe-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let fake = Self(folder);
            // A child sh writes the script, so this process never holds it open for writing.
            let script = format!("#!/bin/sh\nfor last; do :; done\n{body}");
            let write = r#"printf '%s\n' "$2" > "$1" && chmod +x "$1""#;
            let status = Command::new("sh")
                .args(["-c", write, "sh"])
                .arg(fake.0.join("ssh"))
                .arg(script)
                .status()
                .unwrap();
            assert!(status.success());
            fake
        }

        fn probe(&self) -> Result<Probed, SshProbeError> {
            let key = self.0.join("test-key");
            let target = SshTarget::new("builder", "host.example", key, None).unwrap();
            let target = target.with_program(self.0.join("ssh").to_str().unwrap());
            probe_over_ssh(&target, Duration::from_secs(30))
        }
    }

    impl Drop for FakeSsh {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_probe_of_this_machine_fills_the_card() {
        let probed = FakeSsh::new("local", r#"exec sh -c "$last""#).probe().unwrap();
        assert_eq!(probed.os, Os::Linux);
        assert!(probed.memory_mib > 0 && probed.cores > 0, "{probed:?}");
        assert!(probed.programs.contains_key("git"), "{probed:?}");
    }

    #[test]
    fn a_device_that_answers_only_powershell_is_windows() {
        let body = r#"case $last in
  powershell*OSVersion*) printf 'os=windows\r\nos_version=10.0\r\n' ;;
  powershell*TotalPhysicalMemory*) printf 'memory_mib=8192\r\n' ;;
  powershell*Win32_Processor*) printf 'cores=4\r\ncpu_model=cpu-y\r\n' ;;
  powershell*program:git=*) printf 'program:git=git version 2\r\n' ;;
  powershell*) ;;
  *) exit 1 ;;
esac"#;
        let expected = Probed {
            os: Os::Windows,
            os_version: "10.0".into(),
            memory_mib: 8192,
            cores: 4,
            cpu_model: "cpu-y".into(),
            programs: [("git".into(), "git version 2".into())].into(),
            claude_version: None,
        };
        assert_eq!(FakeSsh::new("windows", body).probe(), Ok(expected));
    }

    #[test]
    fn an_unreachable_device_gets_no_second_try() {
        // The reason names the form of the last command that came.
        let body = r#"case $last in sh*) echo first ;; *) echo second ;; esac >&2; exit 255"#;
        let expected = SshProbeError::Ssh(SshRunError::Unreachable("first".to_string()));
        assert_eq!(FakeSsh::new("lost", body).probe(), Err(expected));
    }
}
