//! One command run over ssh with a time limit (R-061, R-064).

use std::process::Command;
use std::time::Duration;

use crate::ssh::SshTarget;
use crate::sshchild::{SshRunError, run_bounded};

/// How many of the last characters of stderr are kept.
const STDERR_CHARS: usize = 2000;

/// What a command that ran on the device gave back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshOutput {
    pub code: i32,
    pub stdout: Vec<u8>,
    /// Lossy, trimmed, at most the last 2000 characters.
    pub stderr: String,
}

/// Runs `command` on the device of `target`, with `input` on its stdin, for at most `limit`.
pub fn run(target: &SshTarget, command: &str, input: &[u8], limit: Duration) -> Result<SshOutput, SshRunError> {
    let mut ssh = Command::new(target.program());
    ssh.args(target.args(command));
    let (status, stdout, stderr) = run_bounded(ssh, input, limit)?;
    let stderr = String::from_utf8_lossy(&stderr);
    let stderr = stderr.trim();
    match status.code() {
        None => Err(SshRunError::Unreachable("ssh was ended by a signal".to_string())),
        Some(255) => {
            let first = stderr.lines().next().unwrap_or_default();
            Err(SshRunError::Unreachable(first.to_string()))
        }
        Some(code) => {
            let cut = stderr.chars().count().saturating_sub(STDERR_CHARS);
            Ok(SshOutput {
                code,
                stdout,
                stderr: stderr.chars().skip(cut).collect(),
            })
        }
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A stand-in ssh that runs its last argument in the local sh.
    struct FakeSsh(PathBuf);

    impl FakeSsh {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("kapel-sshrun-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let fake = Self(folder);
            // A child sh writes the script, so this process never holds it open for writing.
            let script = "#!/bin/sh\nfor last; do :; done\nexec sh -c \"$last\"";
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

        fn run(&self, command: &str, input: &[u8]) -> Result<SshOutput, SshRunError> {
            let key = self.0.join("test-key");
            let target = SshTarget::new("builder", "host.example", key, None).unwrap();
            let target = target.with_program(self.0.join("ssh").to_str().unwrap());
            run(&target, command, input, Duration::from_secs(10))
        }
    }

    impl Drop for FakeSsh {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_output_the_exit_code_and_stdin_make_the_round_trip() {
        let command = "cat; echo ' warn ' >&2; exit 3";
        let result = FakeSsh::new("round").run(command, b"hello\n");
        let expected = SshOutput {
            code: 3,
            stdout: b"hello\n".to_vec(),
            stderr: "warn".to_string(),
        };
        assert_eq!(result, Ok(expected));
    }

    #[test]
    fn exit_code_255_is_unreachable_with_the_first_line() {
        let command = "echo 'no route' >&2; echo more >&2; exit 255";
        let result = FakeSsh::new("lost").run(command, b"");
        assert_eq!(result, Err(SshRunError::Unreachable("no route".to_string())));
    }

    #[test]
    fn stderr_is_cut_to_its_last_2000_characters() {
        let input = vec![b'x'; 3000];
        let command = "cat >&2; printf end >&2";
        let output = FakeSsh::new("long").run(command, &input).unwrap();
        assert_eq!(output.stderr, format!("{}end", "x".repeat(1997)));
    }
}
