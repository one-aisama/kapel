//! The command line of a remote Claude Code session on Linux, over ssh (R-005, R-013, R-057).

use kapel_device::{SshTarget, linux_script, quote_sh};

/// The program and its arguments that run `claude` with `flags` in `folder` on the device of `target`.
///
/// The stream goes through the ssh pipe unchanged, with the hooks and permission answers in it.
/// The session uses the device's own Claude Code login: no key, token or variable is passed.
pub fn linux_launch(target: &SshTarget, folder: &str, claude: &str, flags: &[String]) -> (String, Vec<String>) {
    let mut script = format!("cd {} && exec {}", quote_sh(folder), quote_sh(claude));
    for flag in flags {
        script.push(' ');
        script.push_str(&quote_sh(flag));
    }
    (target.program().to_string(), target.args(&linux_script(&script)))
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    /// A temp folder with a stand-in ssh and a stand-in claude.
    struct Stand(PathBuf);

    impl Drop for Stand {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A child sh writes the script, so this process never holds it open for writing.
    fn write_script(path: &Path, body: &str) -> std::io::Result<()> {
        let write = r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod +x "$1""#;
        let status = Command::new("sh")
            .args(["-c", write, "sh"])
            .arg(path)
            .arg(body)
            .status()?;
        assert!(status.success());
        Ok(())
    }

    #[test]
    fn the_folder_is_entered_the_flags_stay_whole_and_stdin_passes() -> Result<(), Box<dyn std::error::Error>> {
        let stand = Stand(std::env::temp_dir().join(format!("kapel-remotelaunch-{}", std::process::id())));
        let folder = stand.0.join("it's a $HOME folder");
        std::fs::create_dir_all(&folder)?;
        let ssh = stand.0.join("ssh");
        write_script(&ssh, "for last; do :; done\nexec sh -c \"$last\"")?;
        let claude = stand.0.join("stand in claude");
        write_script(&claude, "pwd\nprintf '%s\\n' \"$@\"\ncat")?;
        let target = SshTarget::new("builder", "host.example", stand.0.join("test-key"), None)?;
        let target = target.with_program(&ssh.to_string_lossy());
        let settings = r#"{"hooks": {"Stop": "it's $HOME; `x` && true"}}"#;
        let flags = ["--verbose", "--settings", settings].map(String::from);
        let folder = folder.to_string_lossy();

        let (program, args) = linux_launch(&target, &folder, &claude.to_string_lossy(), &flags);
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let line = "{\"type\":\"user\"}\n";
        // The handle is dropped at the end of the statement, so the stand-in sees the end of input.
        child.stdin.take().ok_or("no stdin")?.write_all(line.as_bytes())?;
        let output = child.wait_with_output()?;

        assert!(output.status.success(), "{output:?}");
        let expected = format!("{folder}\n--verbose\n--settings\n{settings}\n{line}");
        assert_eq!(String::from_utf8(output.stdout)?, expected);
        Ok(())
    }
}
