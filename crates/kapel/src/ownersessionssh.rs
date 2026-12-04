//! The owner session on an ssh device: its folder check and its remote command (R-004, R-005).
//!
//! The folder check and the upload of a windows launcher run in place and wait for the device.

use crate::claudeargs::claude_flags;
use crate::pagessshfolders;
use crate::remotelaunch::{launcher_text, linux_launch, windows_launch};
use kapel_core::pages::Refusal;
use kapel_device::{Os, SshDevice};
use kapel_sessions::SessionRecord;

/// An ssh device of the local config and its system.
pub struct Far {
    pub device: SshDevice,
    pub os: Os,
}

impl Far {
    /// Ends with a refusal unless `folder` is an existing folder on this device.
    pub fn folder(&self, folder: &str) -> Result<(), Refusal> {
        // The listing takes an empty path for the root folder of the device.
        if folder.is_empty() {
            return Err(Refusal::Refused("no folder is chosen".into()));
        }
        pagessshfolders::list(&self.device, folder).map(drop)
    }

    /// The program and its arguments that run the session of `record` in its folder on this device;
    /// `extra` goes after the session's flags. A windows device gets its launcher uploaded first
    /// and runs its own `claude`, not the program named here.
    pub fn command(
        &self,
        claude: &str,
        record: &SessionRecord,
        extra: Vec<String>,
    ) -> Result<(String, Vec<String>), String> {
        let flags = claude_flags(record, extra);
        if self.os != Os::Windows {
            return Ok(linux_launch(&self.device.target, &record.folder, claude, &flags));
        }
        let text = launcher_text(&record.folder, "claude", &flags)?;
        let path = format!("{}/{}.cmd", self.device.root, record.number);
        windows_launch(&self.device.target, &path, &text).map_err(|why| {
            // Only the refusal of the path is passed on: a failed upload quotes what ssh printed.
            if why.starts_with("the launcher path") {
                why
            } else {
                format!("the upload of the launcher to the device {} failed", record.device)
            }
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::remoteclone::tests::Fixture;
    use kapel_model::Role;
    use kapel_sessions::{Effort, NewSession, Permissions, SystemRef};

    fn record(folder: &str) -> Result<SessionRecord, Box<dyn std::error::Error>> {
        let parameters = NewSession {
            device: "dev-a".into(),
            folder: folder.into(),
            role: Role::Executor,
            model: "model-o".into(),
            effort: Effort::High,
            permissions: Permissions::Plan,
            started_by: None,
        };
        let system = SystemRef {
            name: "web".into(),
            package_version: "1".into(),
        };
        Ok(SessionRecord::new(parameters, system, "owner-7".into())?)
    }

    #[test]
    fn the_command_of_an_owner_session_has_a_linux_and_a_windows_form() -> Result<(), Box<dyn std::error::Error>> {
        let script = r#"for last; do :; done
case "$last" in *WriteAllText*) printf '%s' "$last" > "$0.upload"; exec cat > "$0.launcher" ;; esac"#;
        let fixture = Fixture::new("owner-command", script);
        let mut far = Far {
            device: fixture.remote().device,
            os: Os::Linux,
        };
        let extra = vec!["--resume".to_string(), "h-1".to_string()];
        let (program, args) = far.command("stand-claude", &record("/work/a b")?, extra.clone())?;
        assert_eq!(program, fixture.0.join("ssh").to_string_lossy());
        let command = args.last().ok_or("no command")?;
        for part in ["/work/a b", "stand-claude", "model-o", "--resume"] {
            assert!(command.contains(part), "{part}: {command}");
        }

        (far.os, far.device.root) = (Os::Windows, "C:/kapel".into());
        let (_, args) = far.command("stand-claude", &record(r"C:\a b")?, extra)?;
        assert_eq!(args.last().map(String::as_str), Some(r#""C:\kapel\owner-7.cmd""#));
        let upload = std::fs::read_to_string(fixture.0.join("ssh.upload"))?;
        assert!(upload.contains("WriteAllText('C:/kapel/owner-7.cmd'"), "{upload}");
        let launcher = std::fs::read_to_string(fixture.0.join("ssh.launcher"))?;
        let start = "@echo off\r\ncd /d \"C:\\a b\" || exit /b 1\r\nclaude \"--output-format\"";
        assert!(launcher.starts_with(start), "{launcher}");
        assert!(launcher.contains("\"--resume\" \"h-1\""), "{launcher}");
        Ok(())
    }

    #[test]
    fn a_missing_folder_of_an_ssh_device_is_refused() {
        // The stand-in runs a linux check in the local sh and answers a windows one by the folder's name.
        let script = r#"for last; do :; done
case "$last" in *absent*) exit 3 ;; powershell*) exit 0 ;; esac
exec sh -c "$last""#;
        let fixture = Fixture::new("owner-folder", script);
        let mut far = Far {
            device: fixture.remote().device,
            os: Os::Linux,
        };
        let here = fixture.0.display().to_string();
        far.device.root = here.clone();
        let missing = Refusal::Refused("the folder does not exist".into());
        assert_eq!(far.folder(&here), Ok(()));
        assert_eq!(far.folder(&format!("{here}/none")), Err(missing.clone()));
        let empty = Refusal::Refused("no folder is chosen".into());
        assert_eq!(far.folder(""), Err(empty));

        (far.os, far.device.root) = (Os::Windows, "C:/kapel".into());
        assert_eq!(far.folder(r"C:\work"), Ok(()));
        assert_eq!(far.folder(r"C:\absent"), Err(missing));
    }
}
