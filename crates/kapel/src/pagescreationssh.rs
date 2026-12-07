//! The creation session of a new project on an ssh device: its folder check and its launch over ssh (R-142, R-005).

use crate::centerlaunch::gifted_launch;
use crate::claudeargs::claude_flags;
use crate::host::{Launching, Tag};
use crate::pagescreation::{CreationParts, center_start};
use crate::pagessshfolders;
use crate::remotelaunch::{linux_launch, login_launcher_text, windows_session_launch};
use crate::winfiles;
use kapel_core::pages::Refusal;
use kapel_device::{Os, SshDevice, SshRunError, run};
use kapel_journal::Recorded;
use kapel_link::NewProject;
use kapel_project::folders::FolderError;
use kapel_sessions::author_rules;
use std::time::Duration;

/// How long the folder check on a windows device may take.
const CHECK_LIMIT: Duration = Duration::from_secs(30);

/// Ends with a refusal unless `folder` is an existing folder on the windows device `device`.
/// No reason holds what ssh or the device printed: that may name the address, the user or the key.
fn windows_folder(device: &SshDevice, folder: &str) -> Result<(), Refusal> {
    // cmd reads the first four inside double quotes; PowerShell takes the curly marks for its single quote.
    if folder.contains(['"', '%', '\r', '\n', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}']) {
        return Err(Refusal::Refused(format!("this folder cannot be quoted: {folder}")));
    }
    let folder = folder.replace('\'', "''");
    let test = format!("if (Test-Path -LiteralPath '{folder}' -PathType Container) {{ exit 0 }} else {{ exit 3 }}");
    let command = format!("powershell -NoProfile -Command \"{test}\"");
    let output = run(&device.target, &command, b"", CHECK_LIMIT).map_err(|error| {
        let why = match error {
            SshRunError::Unreachable(_) => "it is unreachable".to_string(),
            other => other.to_string(),
        };
        Refusal::Unavailable(format!("no answer from the device {}: {why}", device.id.as_str()))
    })?;
    let error = match output.code {
        0 => return Ok(()),
        3 => FolderError::Missing,
        code => FolderError::Io(format!("exit code {code} on the device")),
    };
    Err(Refusal::Refused(error.to_string()))
}

/// Builds, without launching it, the creation session of `new` in its folder on `device`, whose system is `os`.
pub fn creation_launching_ssh(
    parts: &CreationParts,
    events: &[Recorded],
    new: &NewProject,
    device: &SshDevice,
    os: Os,
) -> Result<Launching, Refusal> {
    // The listing takes an empty path for the root folder of the device.
    if new.folder.is_empty() {
        return Err(Refusal::Refused("no folder is chosen".into()));
    }
    if os == Os::Windows {
        windows_folder(device, &new.folder)?;
    } else {
        pagessshfolders::list(device, &new.folder)?;
    }
    let started = center_start(parts, events, new).map_err(Refusal::Refused)?;
    let (launch, notes) = gifted_launch(&started, &new.name, events, os, author_rules(), String::new(), None)
        .map_err(Refusal::Refused)?;
    let record = started.record;
    // A windows launcher takes no quoted JSON: the long arguments go to files under the device root.
    let (args, files) = if os == Os::Windows {
        winfiles::file_args(&launch.args, &device.root, record.number.as_str()).map_err(Refusal::Refused)?
    } else {
        (launch.args, Vec::new())
    };
    let flags = claude_flags(&record, args);
    let login = parts.host.connection_dir(record.connection.as_deref());
    let login = login.as_deref();
    let (program, args) = if os == Os::Windows {
        let text = login_launcher_text(&new.folder, "claude", &flags, login).map_err(Refusal::Refused)?;
        let path = format!("{}/{}.cmd", device.root, record.number);
        windows_session_launch(&device.target, &new.device, &files, &path, &text).map_err(Refusal::Refused)?
    } else {
        linux_launch(&device.target, &new.folder, &parts.claude, &flags, login)
    };
    Ok(Launching {
        folder: None,
        tag: Tag {
            record,
            unit: String::new(),
        },
        program,
        args,
        hooks: launch.hooks,
        rule: launch.rule,
        prompt: started.prompt,
        pin: parts.pin.clone(),
        notes,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::pageslive::HostLive;
    use crate::serve::tests::sample;
    use crate::wire_register::register_event;
    use kapel_claude::Incoming;
    use kapel_claude::session::Answer;
    use kapel_core::core::Core;
    use kapel_device::parse_ssh_devices;
    use kapel_journal::Who;
    use kapel_pages::live::Live;
    use kapel_project::card::ProjectKind;
    use kapel_sessions::Effort;
    use serde_json::json;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn a_creation_launch_over_ssh_is_built_for_an_existing_folder() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("creationssh")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let ssh = dir.0.join("ssh");
        // A child writes the script: no handle of this process can keep it busy when it is run.
        let stand = r#"#!/bin/sh
for last; do :; done
printf '%s\n' "$last" >> "$0.commands"
case "$last" in
*absent*) exit 3 ;;
*WriteAllText*/nolaunch/*.cmd*) echo printed-by-ssh >&2; exit 5 ;;
*WriteAllText*/nolaunch/*) exec cat > /dev/null ;;
*WriteAllText*/denied/*) echo printed-by-ssh >&2; exit 5 ;;
*WriteAllText*) name=${last#*C:/kapel/}; exec cat > "$0.${name%%\'*}" ;;
powershell*) exit 0 ;;
esac
exec sh -c "$last"
"#;
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = std::process::Command::new("sh");
        assert!(sh.args(["-c", write, "sh", stand]).arg(&ssh).status()?.success());
        let config = format!(
            "[[ssh_device]]\nid = 'far'\nuser = 'someone'\naddress = 'host'\nkey = '/test-key'\n\
             root = 'C:/kapel'\nprojects = []\nenv_version = '1'\nssh = '{}'\n",
            ssh.display()
        );
        let device = parse_ssh_devices(&config)?.remove(0);
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: "claude".into(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let new = NewProject {
            name: "demo".into(),
            connection: "conn-a".into(),
            device: "far".into(),
            folder: folder.to_string_lossy().into_owned(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        };
        // The root of a device tells its folder list which system it is.
        let mut linux = device.clone();
        linux.root = "/kapel".into();
        let build = |new: &NewProject, os| {
            let device = if os == Os::Windows { &device } else { &linux };
            creation_launching_ssh(&parts, core.events_after(0), new, device, os)
        };
        let missing = NewProject {
            folder: dir.0.join("none").to_string_lossy().into_owned(),
            ..new.clone()
        };
        let on_windows = |folder: &str| NewProject {
            folder: folder.into(),
            ..new.clone()
        };
        for (refused, os, reason) in [
            (&missing, Os::Linux, "does not exist"),
            (&on_windows(r"C:\absent"), Os::Windows, "does not exist"),
            (&on_windows("C:\\a\"b"), Os::Windows, "cannot be quoted"),
            (&on_windows("C:\\work\\"), Os::Windows, "cmd cannot take"),
        ] {
            let error = build(refused, os).err();
            assert!(
                matches!(&error, Some(Refusal::Refused(why)) if why.contains(reason)),
                "{error:?}"
            );
        }
        // Both branches allow a write inside the project folder only, and no Bash.
        let guarded = |launching: &mut Launching, inside: &str| {
            for (tool, input, allowed) in [
                ("Write", json!({ "file_path": inside }), true),
                ("Write", json!({ "file_path": "/elsewhere/a.md" }), false),
                ("Bash", json!({ "command": "ls" }), false),
            ] {
                let answer = (launching.rule)(&Incoming::CanUseTool {
                    request_id: "q".into(),
                    tool_name: tool.into(),
                    input,
                });
                assert_eq!(matches!(answer, Some(Answer::Allow)), allowed, "{tool}: {answer:?}");
                assert_eq!(matches!(answer, Some(Answer::Deny(_))), !allowed, "{tool}: {answer:?}");
            }
        };
        let mut launching = build(&new, Os::Linux).map_err(|why| format!("{why:?}"))?;
        assert_eq!(launching.program, ssh.to_string_lossy());
        let command = launching.args.last().ok_or("no command")?;
        assert!(command.contains(&new.folder), "{command}");
        assert!(launching.notes.take().is_empty());
        guarded(&mut launching, &format!("{}/a.md", new.folder));
        std::fs::remove_file(dir.0.join("ssh.commands"))?;
        let mut launching = build(&on_windows(r"C:\it's here"), Os::Windows).map_err(|why| format!("{why:?}"))?;
        let name = format!("{}.cmd", launching.tag.record.number);
        let run = format!("\"C:\\kapel\\{name}\"");
        assert_eq!(launching.args.last(), Some(&run));
        assert!(launching.notes.take().is_empty());
        guarded(&mut launching, r"C:\it's here\a.md");
        let commands = std::fs::read_to_string(dir.0.join("ssh.commands"))?;
        let commands: Vec<&str> = commands.lines().collect();
        assert!(
            commands[0].contains(r"Test-Path -LiteralPath 'C:\it''s here'"),
            "{commands:?}"
        );
        let last = commands.last().ok_or("no upload")?;
        assert!(last.contains(&format!("WriteAllText('C:/kapel/{name}'")), "{last}");
        let launcher = std::fs::read_to_string(dir.0.join(format!("ssh.{name}")))?;
        let start = "@echo off\r\ncd /d \"C:\\it's here\" || exit /b 1\r\nclaude \"--output-format\"";
        assert!(launcher.starts_with(start), "{launcher}");
        let number = launching.tag.record.number.to_string();
        for file in ["settings.json", "mcp-config.json"] {
            let path = format!("C:/kapel/{number}.{file}");
            assert!(launcher.contains(&format!("\"{path}\"")), "{launcher}");
            let upload = format!("WriteAllText('{path}'");
            assert!(commands.iter().any(|c| c.contains(&upload)), "{commands:?}");
            let text = std::fs::read_to_string(dir.0.join(format!("ssh.{number}.{file}")))?;
            assert!(serde_json::from_str::<serde_json::Value>(&text).is_ok(), "{text}");
        }
        let here = on_windows(r"C:\work");
        let failed = |root: &str| {
            let mut denied = device.clone();
            denied.root = root.into();
            creation_launching_ssh(&parts, core.events_after(0), &here, &denied, Os::Windows).err()
        };
        // The gift file fails first in one root, the launcher alone in the other.
        for (root, before, after) in [
            ("C:/kapel/denied", "", ".settings.json"),
            ("C:/kapel/nolaunch", "the launcher ", ".cmd"),
        ] {
            let error = failed(root);
            let Some(Refusal::Refused(why)) = &error else {
                return Err(format!("{error:?}").into());
            };
            let start = format!("the upload of {before}");
            let end = format!("{after} to the device far failed");
            assert!(why.starts_with(&start) && why.ends_with(&end), "{why}");
            assert!(!why.contains('/') && !why.contains("printed-by-ssh"), "{why}");
        }
        Ok(())
    }

    #[test]
    fn a_creation_session_runs_in_the_folder_of_an_ssh_device() -> Result<(), Box<dyn std::error::Error>> {
        let (dir, folder) = sample("creationsshlive")?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let who: Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "demo", ProjectKind::New, who)?;
        core.record(registered.ok_or("already registered")?.1)?;
        let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let (ssh, claude) = (dir.0.join("ssh"), dir.0.join("claude"));
        let stand_ssh = "#!/bin/sh\nfor last; do :; done\nexec sh -c \"$last\"\n";
        let stand_claude = r#"#!/bin/sh
{ pwd -P; while read -r line; do printf '%s\n' "$line"; case "$line" in *'"type":"user"'*) break ;; esac; done
} > "$0.part" && mv "$0.part" "$0.seen"
cat > /dev/null
"#;
        for (path, script) in [(&ssh, stand_ssh), (&claude, stand_claude)] {
            // A child writes the script: no handle of this process can keep it busy when it is run.
            let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
            let mut sh = std::process::Command::new("sh");
            assert!(sh.args(["-c", write, "sh", script]).arg(path).status()?.success());
        }
        let config = format!(
            "[[ssh_device]]\nid = 'far'\nuser = 'someone'\naddress = 'host'\nkey = '/test-key'\n\
             root = '/work'\nprojects = []\nenv_version = '1'\nssh = '{}'\n",
            ssh.display()
        );
        let parts = CreationParts {
            host: Arc::new(Host::new()?),
            claude: claude.to_string_lossy().into_owned(),
            model: "model-c".into(),
            effort: Effort::Low,
            pin: None,
        };
        let new = NewProject {
            name: "demo".into(),
            connection: "conn-a".into(),
            device: "far".into(),
            folder: folder.to_string_lossy().into_owned(),
            extra_connections: Vec::new(),
            extra_devices: Vec::new(),
            system: "web".into(),
            idea: String::new(),
        };
        let devices = parse_ssh_devices(&config)?;
        let mut live = HostLive::new(parts.host.clone())
            .with_ssh_devices(devices)
            .with_creation(Arc::new(parts));
        let missing = NewProject {
            folder: dir.0.join("none").to_string_lossy().into_owned(),
            ..new.clone()
        };
        let unknown = NewProject {
            device: "other".into(),
            ..new.clone()
        };
        for (refused, reason) in [(missing, "does not exist"), (unknown, "not on other")] {
            let answer = live.start_creation_session(&mut core, &refused);
            assert!(
                matches!(&answer, Err(Refusal::Refused(why)) if why.contains(reason)),
                "{answer:?}"
            );
        }
        assert_eq!(live.start_creation_session(&mut core, &new), Ok(()));
        let seen_file = dir.0.join("claude.seen");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        let ran_in = seen.lines().next().map(std::path::PathBuf::from);
        assert_eq!(ran_in, Some(folder.canonicalize()?));
        assert!(seen.contains("Create the new project"), "{seen}");
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let event = events.find(|e| e.kind == "session_created");
        let data = event.and_then(|e| e.data.as_ref()).ok_or("no session record")?;
        assert_eq!(data["device"], "far");
        Ok(())
    }
}
