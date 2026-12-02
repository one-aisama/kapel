//! A git handle on a remote device: the unit folder and the bare repository outside the agent's reach (R-005, R-015).

use std::time::Duration;

use kapel_device::sshconfig::SshDevice;
use kapel_device::sshrun::{self, SshOutput};
use kapel_device::{Os, command_line};

/// The longest one git command on the device may take.
const LIMIT: Duration = Duration::from_secs(600);

/// The repositories of one project on one ssh device.
#[derive(Debug, Clone)]
pub struct RemoteRepo {
    pub device: SshDevice,
    pub os: Os,
    pub project: String,
}

impl RemoteRepo {
    /// The folder the agent of `unit` works in.
    pub fn folder(&self, unit: &str) -> String {
        format!("{}/{}/{unit}", self.device.root, self.project)
    }

    /// The bare repository of `unit` that Kapel keeps outside the agent's write root.
    pub fn judge(&self, unit: &str) -> String {
        format!("{}.git", self.folder(unit))
    }

    /// Runs git with `args` on the device; a non-zero exit of git is still an output.
    pub fn git(&self, args: &[&str], env: &[(&str, &str)], input: &[u8]) -> Result<SshOutput, String> {
        let argv: Vec<&str> = std::iter::once("git").chain(args.iter().copied()).collect();
        let line = command_line(self.os, env, &argv).map_err(|error| error.to_string())?;
        sshrun::run(&self.device.target, &line, input, LIMIT).map_err(|error| error.to_string())
    }

    /// Like `git` without env, but a non-zero exit is an error.
    #[allow(dead_code, reason = "the remote clone unit uses it next")]
    fn checked(&self, args: &[&str], input: &[u8]) -> Result<(), String> {
        let output = self.git(args, &[], input)?;
        if output.code == 0 {
            return Ok(());
        }
        Err(failure(args, output.code, &output.stderr))
    }
}

#[allow(dead_code, reason = "the remote clone unit uses it next")]
fn failure(args: &[&str], code: i32, stderr: &str) -> String {
    format!("git {} failed with exit code {code}: {}", args.join(" "), stderr.trim())
}

/// A project or unit name that is one plain path part and cannot be taken for an option.
#[allow(dead_code, reason = "the remote clone unit uses it next")]
fn plain_name(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    !name.is_empty() && !name.starts_with('-') && name.chars().all(allowed)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use kapel_device::{DeviceId, Kind, SshTarget};
    use std::path::PathBuf;
    use std::process::Command;

    /// A temp folder with a stand-in ssh.
    struct Fixture(PathBuf);

    impl Fixture {
        /// `script` is the body of the stand-in ssh.
        fn new(name: &str, script: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("kapel-remoteclone-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            // A child sh writes the script, so this process never holds it open for writing.
            let write = r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod +x "$1""#;
            let mut sh = Command::new("sh");
            sh.args(["-c", write, "sh"]).arg(folder.join("ssh")).arg(script);
            assert!(sh.status().unwrap().success());
            Self(folder)
        }

        fn remote(&self) -> RemoteRepo {
            let target = SshTarget::new("builder", "host.example", self.0.join("test-key"), None).unwrap();
            let device = SshDevice {
                id: DeviceId::new("dev-a").unwrap(),
                target: target.with_program(self.0.join("ssh").to_str().unwrap()),
                root: "/dev/root".to_string(),
                projects: vec!["proj-a".into()],
                env_version: "0.1".into(),
                kind: Kind::Own,
                limiter: Vec::new(),
                busy_code: 78,
            };
            RemoteRepo {
                device,
                os: Os::Linux,
                project: "proj-a".into(),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    const LOCAL_SH: &str = r#"for last; do :; done; exec sh -c "$last""#;

    #[test]
    fn the_folder_and_the_judge_are_under_the_device_root() {
        let remote = Fixture::new("names", LOCAL_SH).remote();
        assert_eq!(remote.folder("U-1"), "/dev/root/proj-a/U-1");
        assert_eq!(remote.judge("U-1"), "/dev/root/proj-a/U-1.git");
    }

    #[test]
    fn git_runs_through_the_stand_in_and_a_failure_is_an_output() {
        let fixture = Fixture::new("run", LOCAL_SH);
        let remote = fixture.remote();
        let output = remote.git(&["--version"], &[], b"").unwrap();
        assert_eq!(output.code, 0);
        assert!(String::from_utf8_lossy(&output.stdout).starts_with("git version"));
        let bad = remote.git(&["no-such-command"], &[], b"").unwrap();
        assert_ne!(bad.code, 0);
        assert!(bad.stderr.contains("no-such-command"), "{}", bad.stderr);
    }

    #[test]
    fn checked_names_the_git_words_and_the_stderr() {
        let fixture = Fixture::new("checked", LOCAL_SH);
        let remote = fixture.remote();
        assert_eq!(remote.checked(&["--version"], b""), Ok(()));
        let error = remote.checked(&["no-such-command", "-q"], b"").unwrap_err();
        assert!(
            error.starts_with("git no-such-command -q failed with exit code "),
            "{error}"
        );
        assert!(error.contains("not a git command"), "{error}");
        assert_eq!(
            failure(&["a", "b"], 3, " oops \n"),
            "git a b failed with exit code 3: oops"
        );
    }

    #[test]
    fn only_plain_names_pass() {
        for good in ["U-1", "proj_a", "x"] {
            assert!(plain_name(good), "{good}");
        }
        for bad in ["", "-x", "a/b", "..", "a b", "\u{e9}"] {
            assert!(!plain_name(bad), "{bad:?}");
        }
    }
}
