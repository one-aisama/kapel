//! The sandbox prefix of a remote Linux device, proven by a probe before any step uses it (R-077, R-053).

use std::time::Duration;

use kapel_device::sshrun::{self, SshOutput};
use kapel_device::{linux_script, quote_sh};

use crate::remoteclone::RemoteRepo;
use crate::remotesandbox::sandbox_words;

/// How long the home question and the probe may take.
const SHORT_SECS: u64 = 120;

/// The quoted sandbox words to put before a command run in `folder` on the device. `None` if
/// the device cannot be asked or the sandbox does not work: a step never runs unsandboxed.
pub fn sandbox_prefix(remote: &RemoteRepo, folder: &str) -> Option<String> {
    let ask = |script: &str| -> Option<SshOutput> {
        let limit = Duration::from_secs(SHORT_SECS);
        sshrun::run(&remote.device.target, &linux_script(script), b"", limit).ok()
    };
    let home = ask(r#"printf %s "$HOME""#)?;
    let home = String::from_utf8(home.stdout).ok().filter(|home| !home.is_empty())?;
    let (root, project) = (&remote.device.root, &remote.project);
    let (cargo, build) = (format!("{root}/{project}.cargo"), format!("{root}/{project}.build"));
    let wrap = sandbox_words(&home, folder, &cargo, &build)?;
    let wrap = wrap.iter().map(|word| quote_sh(word)).collect::<Vec<_>>().join(" ");
    let make = format!("mkdir -p {} {}", quote_sh(&cargo), quote_sh(&build));
    let probe = ask(&format!(
        "{make} && cd {} && timeout -k 5 30 {wrap} true",
        quote_sh(folder)
    ))?;
    (probe.code == 0).then_some(wrap)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use kapel_device::sshconfig::SshDevice;
    use kapel_device::{DeviceId, Kind, Os, SshTarget};
    use std::path::Path;

    /// The remote of a stand-in ssh that answers by the content of the command: the home question
    /// gets `home`, any other command is logged and ends with `probe`.
    fn remote(dir: &Path, home: &str, probe: &str) -> RemoteRepo {
        let script = format!(
            "for last; do :; done; case \"$last\" in *printf*) printf %s '{home}';; *) printf '%s\\n' \"$last\" >> '{0}/log'; {probe};; esac",
            dir.display()
        );
        let ssh = dir.join("ssh");
        // A child sh writes the script, so this process never holds it open for writing.
        let written = std::process::Command::new("sh")
            .args(["-c", r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod +x "$1""#, "sh"])
            .arg(&ssh)
            .arg(script)
            .status()
            .unwrap();
        assert!(written.success());
        let target = SshTarget::new("builder", "host.example", dir.join("key"), None).unwrap();
        let device = SshDevice {
            id: DeviceId::new("dev-a").unwrap(),
            target: target.with_program(ssh.to_str().unwrap()),
            root: "/srv/root".into(),
            projects: vec!["proj-a".into()],
            env_version: "0.1".into(),
            kind: Kind::Own,
            limiter: vec![],
            busy_code: 78,
        };
        RemoteRepo {
            device,
            os: Os::Linux,
            project: "proj-a".into(),
        }
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("kapel-remoterun-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_good_sandbox_gives_the_quoted_words() {
        let dir = temp("good");
        let prefix = sandbox_prefix(&remote(&dir, "/home/u", "exit 0"), "/srv/root/proj-a/U-1").unwrap();
        assert!(prefix.starts_with("'env' '-i' "), "{prefix}");
        assert!(prefix.ends_with(" '--'"), "{prefix}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failing_probe_gives_none() {
        let dir = temp("probe");
        assert_eq!(
            sandbox_prefix(&remote(&dir, "/home/u", "exit 1"), "/srv/root/proj-a/U-1"),
            None
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_lost_connection_gives_none() {
        let dir = temp("lost");
        assert_eq!(
            sandbox_prefix(&remote(&dir, "/home/u", "exit 255"), "/srv/root/proj-a/U-1"),
            None
        );
        let lost = remote(&dir, "", "exit 0");
        assert_eq!(sandbox_prefix(&lost, "/srv/root/proj-a/U-1"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_probe_is_the_only_command_sent_after_the_home_question() {
        let dir = temp("order");
        sandbox_prefix(&remote(&dir, "/home/u", "exit 0"), "/srv/root/proj-a/U-1");
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert_eq!(log.lines().count(), 1, "{log}");
        assert!(log.contains("timeout -k 5 30 ") && log.contains("mkdir -p"), "{log}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
