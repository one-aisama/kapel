//! The owner session on an ssh device: its folder check and its remote command (R-004, R-005).
//!
//! The folder check and the upload of a windows launcher and its files wait for the device: they are done while the launch
//! is built, which needs no core.

use crate::claudeargs::claude_flags;
use crate::host::{Host, Launching};
use crate::ownersession::{OwnerProject, continuation, prepare};
use crate::pagescreation::{CreationParts, launch_recorded};
use crate::pagessshfolders;
use crate::remotelaunch::{linux_launch, login_launcher_text, windows_launch, windows_upload_all};
use crate::winfiles;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_device::{Os, SshDevice};
use kapel_journal::Recorded;
use kapel_sessions::{NewSession, SessionRecord};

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
    /// `extra` goes after the session's flags. A windows device gets the long arguments as files under
    /// its root and its launcher uploaded first, and runs its own `claude`, not the program named here. `host` has the login folders of the connections.
    pub fn command(
        &self,
        host: &Host,
        claude: &str,
        record: &SessionRecord,
        extra: Vec<String>,
    ) -> Result<(String, Vec<String>), String> {
        let (extra, files) = if self.os == Os::Windows {
            // A windows launcher takes no quoted JSON: the long arguments go to files beside it.
            winfiles::file_args(&extra, &self.device.root, &record.number)?
        } else {
            (extra, Vec::new())
        };
        let flags = claude_flags(record, extra);
        let login = host.connection_dir(record.connection.as_deref());
        let login = login.as_deref();
        if self.os != Os::Windows {
            let target = &self.device.target;
            return Ok(linux_launch(target, &record.folder, claude, &flags, login));
        }
        let text = login_launcher_text(&record.folder, "claude", &flags, login)?;
        let path = format!("{}/{}.cmd", self.device.root, record.number);
        let target = &self.device.target;
        let uploaded = windows_upload_all(target, &files).and_then(|()| windows_launch(target, &path, &text));
        uploaded.map_err(|why| {
            // Only the refusal of the path is passed on: a failed upload quotes what ssh printed.
            if why.starts_with("the launcher path") {
                why
            } else {
                format!("the upload of the launcher to the device {} failed", record.device)
            }
        })
    }
}

/// Launches the session of `project` with the owner's `parameters` on the ssh device `far` and records it;
/// `message` is its first prompt. A folder that is not on the device is refused before anything is recorded.
pub fn launch_owner_ssh(
    parts: &CreationParts,
    core: &mut Core,
    project: OwnerProject,
    parameters: NewSession,
    message: &str,
    far: &Far,
) -> Result<SessionRecord, Refusal> {
    let launching = owner_launching_ssh(parts, core.events_after(0), project, parameters, message, far)?;
    launch_recorded(parts, core, project.name, launching).map_err(Refusal::Refused)
}

/// Builds, without launching it, the session `launch_owner_ssh` launches.
pub fn owner_launching_ssh(
    parts: &CreationParts,
    events: &[Recorded],
    project: OwnerProject,
    parameters: NewSession,
    message: &str,
    far: &Far,
) -> Result<Launching, Refusal> {
    far.folder(&parameters.folder)?;
    prepare(parts, events, project, parameters, message, None, Some(far)).map_err(Refusal::Refused)
}

/// Continues the `closed` session of `project` with `message` on its ssh device `far` (R-004): a new session
/// with the same parameters and connection, in which the harness resumes the history of the closed one.
pub fn continue_owner_ssh(
    parts: &CreationParts,
    core: &mut Core,
    project: OwnerProject,
    closed: SessionRecord,
    message: &str,
    far: &Far,
) -> Result<SessionRecord, Refusal> {
    let launching = continuation_launching_ssh(parts, core.events_after(0), project, closed, message, far)?;
    launch_recorded(parts, core, project.name, launching).map_err(Refusal::Refused)
}

/// Builds, without launching it, the session `continue_owner_ssh` launches.
pub fn continuation_launching_ssh(
    parts: &CreationParts,
    events: &[Recorded],
    project: OwnerProject,
    closed: SessionRecord,
    message: &str,
    far: &Far,
) -> Result<Launching, Refusal> {
    let (parameters, resumed) = continuation(events, closed).map_err(Refusal::Refused)?;
    far.folder(&parameters.folder)?;
    prepare(parts, events, project, parameters, message, Some(resumed), Some(far)).map_err(Refusal::Refused)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_device::{DeviceId, Kind, SshTarget};
    use kapel_model::Role;
    use kapel_sessions::{Effort, Permissions, SystemRef};

    pub(super) fn parameters(folder: &str) -> NewSession {
        NewSession {
            device: "dev-a".into(),
            folder: folder.into(),
            role: Role::Executor,
            model: "model-o".into(),
            effort: Effort::High,
            permissions: Permissions::Plan,
            started_by: None,
        }
    }

    fn record(folder: &str) -> Result<SessionRecord, Box<dyn std::error::Error>> {
        let system = SystemRef {
            name: "web".into(),
            package_version: "1".into(),
        };
        Ok(SessionRecord::new(parameters(folder), system, "owner-7".into())?)
    }

    #[test]
    fn the_command_of_an_owner_session_has_a_linux_and_a_windows_form() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-ownersessionssh", "command")?;
        let launcher_file = dir.join("ssh.launcher");
        let script = format!(
            "note-args\n\
             case-arg\trefused/owner-7.settings.json\teprint\twhat-ssh-printed\n\
             case-arg\trefused/owner-7.settings.json\texit\t3\n\
             case-arg\tWriteAllText\tsave-input\t{}\n",
            launcher_file.display()
        );
        let ssh = crate::standin::install(&dir, "ssh", &script)?;
        let program_path = ssh.to_str().ok_or("not utf-8")?;
        let target = SshTarget::new("builder", "host.example", dir.join("test-key"), None)?;
        let mut far = Far {
            device: SshDevice {
                id: DeviceId::new("dev-a").map_err(|why| format!("{why:?}"))?,
                target: target.with_program(program_path),
                root: "unused".into(),
                projects: vec!["proj-a".into()],
                env_version: "0.1".into(),
                kind: Kind::Own,
                limiter: Vec::new(),
                busy_code: 78,
            },
            os: Os::Linux,
        };
        let extra = vec!["--resume".to_string(), "h-1".to_string()];
        let host = Host::new()?;
        let (program, args) = far.command(&host, "stand-claude", &record("/work/a b")?, extra.clone())?;
        assert_eq!(program, program_path);
        let command = args.last().ok_or("no command")?;
        for part in ["/work/a b", "stand-claude", "model-o", "--resume"] {
            assert!(command.contains(part), "{part}: {command}");
        }

        (far.os, far.device.root) = (Os::Windows, "C:/kapel".into());
        let (_, args) = far.command(&host, "stand-claude", &record(r"C:\a b")?, extra)?;
        assert_eq!(args.last().map(String::as_str), Some(r#""C:\kapel\owner-7.cmd""#));
        let upload = std::fs::read_to_string(format!("{program_path}.seen"))?;
        assert!(upload.contains("WriteAllText('C:/kapel/owner-7.cmd'"), "{upload}");
        let launcher = std::fs::read_to_string(&launcher_file)?;
        let start = "@echo off\r\ncd /d \"C:\\a b\" || exit /b 1\r\nclaude \"--output-format\"";
        assert!(launcher.starts_with(start), "{launcher}");
        assert!(launcher.contains("\"--resume\" \"h-1\""), "{launcher}");

        far.device.root = "C:/refused".into();
        let extra = vec!["--settings".to_string(), "{}".to_string()];
        let refused = far.command(&host, "stand-claude", &record(r"C:\a b")?, extra);
        let why = "the upload of the launcher to the device dev-a failed";
        assert_eq!(refused.err().as_deref(), Some(why));
        Ok(())
    }
}

// Unix only: these stand-in ssh scripts run the remote command through a real shell (exec sh -c).
#[cfg(all(test, unix))]
mod shell_tests {
    use super::tests::parameters;
    use super::*;
    use crate::remoteclone::tests::Fixture;
    use crate::wire_register::register_event;
    use kapel_journal::Who;
    use kapel_project::card::ProjectKind;
    use kapel_project::connections::set_connections;
    use kapel_sessions::{Effort, created_event};
    use kapel_system::connection::{Connection, added_event};
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const DEMO: OwnerProject = OwnerProject {
        name: "demo",
        main_branch: "main",
        plan: "",
    };

    #[test]
    fn an_owner_session_is_launched_and_continued_on_an_ssh_device() -> Result<(), Box<dyn std::error::Error>> {
        // The stand-in keeps the session's command and its input up to the prompt, and a windows launcher;
        // a linux folder check runs in the local sh.
        let script = r#"for last; do :; done
case "$last" in
*WriteAllText*) printf '%s\n' "$last" >> "$0.uploads"; exec cat > "$0.launcher" ;;
powershell*) exit 0 ;;
*.cmd\") cat > /dev/null ;;
*stand-claude*) { printf '%s\n' "$last"; while read -r line; do printf '%s\n' "$line"; case "$line" in *'"type":"user"'*) break ;; esac; done
} > "$0.part" && mv "$0.part" "$0.seen"
cat > /dev/null ;;
*) exec sh -c "$last" ;;
esac"#;
        let fixture = Fixture::new("owner-launch", script);
        let mut far = Far {
            device: fixture.remote().device,
            os: Os::Linux,
        };
        let mut core = Core::open(&fixture.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: "stand-claude".into(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let folder = fixture.0.display().to_string();
        let before = core.events_after(0).to_vec();
        let missing = parameters(&format!("{folder}/none"));
        let refused = launch_owner_ssh(&parts, &mut core, DEMO, missing, "look", &far);
        assert_eq!(
            refused.err(),
            Some(Refusal::Refused("the folder does not exist".into()))
        );
        assert_eq!(core.events_after(0), before);
        let started = launch_owner_ssh(&parts, &mut core, DEMO, parameters(&folder), "look at the tests", &far);
        let record = started.map_err(|why| format!("{why:?}"))?;
        let seen_file = fixture.0.join("ssh.seen");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        for part in [folder.as_str(), "stand-claude", "model-o", "look at the tests"] {
            assert!(seen.contains(part), "{part}: {seen}");
        }
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let event = events.find(|e| e.kind == "session_created");
        let data = event.and_then(|e| e.data.as_ref()).ok_or("no session record")?;
        assert_eq!(data, &serde_json::to_value(&record)?);
        assert_eq!(data["device"], "dev-a");

        let closed = SessionRecord {
            connection: Some("second-login".into()),
            ..record
        };
        let before = core.events_after(0).to_vec();
        let refused = continue_owner_ssh(&parts, &mut core, DEMO, closed.clone(), "go on", &far);
        let why = format!("session {} has no harness session to continue", closed.number);
        assert_eq!(refused.err(), Some(Refusal::Refused(why)));
        assert_eq!(core.events_after(0), before);
        let mut init = created_event(&closed, "demo");
        init.kind = "session_init".into();
        init.data = json!({"harness_session": "h-1"});
        let seq = core.next_seq()?;
        core.record(init.into_event(seq))?;
        std::fs::remove_file(&seen_file)?;
        let next = continue_owner_ssh(&parts, &mut core, DEMO, closed.clone(), "go on", &far);
        let next = next.map_err(|why| format!("{why:?}"))?;
        assert_eq!(next, SessionRecord::resume(&closed, next.number.clone()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        for part in [folder.as_str(), r"'\''--resume'\'' '\''h-1'\''", "model-o", "go on"] {
            assert!(seen.contains(part), "{part}: {seen}");
        }

        (far.os, far.device.root) = (Os::Windows, "C:/kapel".into());
        let closed = SessionRecord {
            folder: r"C:\a b".into(),
            ..closed
        };
        let next = continue_owner_ssh(&parts, &mut core, DEMO, closed.clone(), "go on", &far);
        let next = next.map_err(|why| format!("{why:?}"))?;
        assert_eq!(next, SessionRecord::resume(&closed, next.number.clone()));
        let launcher = std::fs::read_to_string(fixture.0.join("ssh.launcher"))?;
        for part in [
            "cd /d \"C:\\a b\"",
            "\"--resume\" \"h-1\"",
            "\"--model\" \"model-o\"",
            "\"--effort\" \"high\"",
            "\"--permission-mode\" \"plan\"",
        ] {
            assert!(launcher.contains(part), "{part}: {launcher}");
        }
        let uploads = std::fs::read_to_string(fixture.0.join("ssh.uploads"))?;
        let file = format!("C:/kapel/{}.mcp-config.json", next.number);
        assert!(uploads.contains(&format!("WriteAllText('{file}'")), "{uploads}");
        assert!(launcher.contains(&format!("\"--mcp-config\" \"{file}\"")), "{launcher}");
        Ok(())
    }

    #[test]
    fn an_owner_session_on_an_ssh_device_is_prepared_without_the_core() -> Result<(), Box<dyn std::error::Error>> {
        let script = r#"for last; do :; done
case "$last" in *stand-claude*) cat > /dev/null ;; *) exec sh -c "$last" ;; esac"#;
        let fixture = Fixture::new("owner-prepare", script);
        let far = Far {
            device: fixture.remote().device,
            os: Os::Linux,
        };
        let mut core = Core::open(&fixture.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: "stand-claude".into(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let folder = fixture.0.display().to_string();
        // The snapshot is all the preparation sees of the journal.
        let events = core.events_after(0).to_vec();
        let missing = parameters(&format!("{folder}/none"));
        let refused = owner_launching_ssh(&parts, &events, DEMO, missing, "look", &far);
        assert_eq!(
            refused.err(),
            Some(Refusal::Refused("the folder does not exist".into()))
        );
        assert_eq!(core.events_after(0), events);
        let launching = owner_launching_ssh(&parts, &events, DEMO, parameters(&folder), "look", &far);
        let launching = launching.map_err(|why| format!("{why:?}"))?;
        assert_eq!(core.events_after(0), events);
        let record = launch_recorded(&parts, &mut core, "demo", launching)?;
        let mut recorded = core.events_after(0).iter().map(|r| r.event());
        let created = recorded.find(|e| e.kind == "session_created");
        let data = created.and_then(|e| e.data.as_ref()).ok_or("no session record")?;
        assert_eq!(data, &serde_json::to_value(&record)?);

        let mut init = created_event(&record, "demo");
        init.kind = "session_init".into();
        init.data = json!({"harness_session": "h-1"});
        let seq = core.next_seq()?;
        core.record(init.into_event(seq))?;
        let events = core.events_after(0).to_vec();
        let launching = continuation_launching_ssh(&parts, &events, DEMO, record.clone(), "go on", &far);
        let launching = launching.map_err(|why| format!("{why:?}"))?;
        assert_eq!(core.events_after(0), events);
        let next = launch_recorded(&parts, &mut core, "demo", launching)?;
        assert_eq!(next, SessionRecord::resume(&record, next.number.clone()));
        assert!(core.events_after(0).len() > events.len());
        Ok(())
    }

    #[test]
    fn a_new_owner_session_on_an_ssh_device_carries_the_config_folder_of_its_connection()
    -> Result<(), Box<dyn std::error::Error>> {
        let script = r#"for last; do :; done
case "$last" in
*stand-claude*) printf '%s' "$last" > "$0.part" && mv "$0.part" "$0.seen"; cat > /dev/null ;;
*) exec sh -c "$last" ;;
esac"#;
        let fixture = Fixture::new("owner-login", script);
        let far = Far {
            device: fixture.remote().device,
            os: Os::Linux,
        };
        let mut core = Core::open(&fixture.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who.clone())?;
        core.record(registered.ok_or("already registered")?.1)?;
        core.record(added_event(&Connection {
            name: "mapped".into(),
            harness: "claude_code".into(),
            login: "mapped".into(),
            device: "dev-a".into(),
        }))?;
        let names = ["mapped".to_string()];
        let listed = set_connections("demo", core.events_after(0), who, &names, "mapped")?;
        core.record(listed)?;
        let dirs = HashMap::from([("mapped".to_string(), "/logins/mapped".to_string())]);
        let parts = CreationParts {
            host: Arc::new(Host::new()?.with_connection_dirs(dirs)),
            claude: "stand-claude".into(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let folder = fixture.0.display().to_string();
        let started = launch_owner_ssh(&parts, &mut core, DEMO, parameters(&folder), "look", &far);
        started.map_err(|why| format!("{why:?}"))?;
        let seen_file = fixture.0.join("ssh.seen");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        let login = r"export CLAUDE_CONFIG_DIR='\''/logins/mapped'\'' && ";
        assert!(seen.contains(login), "{seen}");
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
