//! The creation session of a new project on an ssh device: its folder check and its launch over ssh (R-142, R-005).

use crate::claudeargs::claude_flags;
use crate::host::{Launching, Tag};
use crate::pagescreation::{CreationParts, center_start};
use crate::pagessshfolders;
use crate::remotelaunch::linux_launch;
use kapel_core::pages::Refusal;
use kapel_device::{Os, SshDevice};
use kapel_journal::Recorded;
use kapel_link::NewProject;
use kapel_sessions::center_rules;

/// Builds, without launching it, the creation session of `new` in its folder on `device`, whose system is `os`.
pub fn creation_launching_ssh(
    parts: &CreationParts,
    events: &[Recorded],
    new: &NewProject,
    device: &SshDevice,
    os: Os,
) -> Result<Launching, Refusal> {
    if os == Os::Windows {
        let why = format!("a creation session does not start on the windows device {}", new.device);
        return Err(Refusal::Refused(why));
    }
    // The listing takes an empty path for the root folder of the device.
    if new.folder.is_empty() {
        return Err(Refusal::Refused("no folder is chosen".into()));
    }
    pagessshfolders::list(device, &new.folder)?;
    let started = center_start(parts, events, new).map_err(Refusal::Refused)?;
    let launch = started.launch(os, center_rules());
    let launch = launch.map_err(|e| Refusal::Refused(e.to_string()))?;
    let record = started.record;
    let flags = claude_flags(&record, launch.args);
    let (program, args) = linux_launch(&device.target, &new.folder, &parts.claude, &flags);
    Ok(Launching {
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
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::pageslive::HostLive;
    use crate::serve::tests::sample;
    use crate::wire_register::register_event;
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
        let write = r#"printf '#!/bin/sh\nfor last; do :; done\nexec sh -c "$last"\n' > "$1" && chmod +x "$1""#;
        let mut sh = std::process::Command::new("sh");
        assert!(sh.args(["-c", write, "sh"]).arg(&ssh).status()?.success());
        let config = format!(
            "[[ssh_device]]\nid = 'far'\nuser = 'someone'\naddress = 'host'\nkey = '/test-key'\n\
             root = '/work'\nprojects = []\nenv_version = '1'\nssh = '{}'\n",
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
        };
        let build = |new: &NewProject, os| creation_launching_ssh(&parts, core.events_after(0), new, &device, os);
        let missing = NewProject {
            folder: dir.0.join("none").to_string_lossy().into_owned(),
            ..new.clone()
        };
        for (refused, os, reason) in [
            (&missing, Os::Linux, "does not exist"),
            (&new, Os::Windows, "windows device far"),
        ] {
            let error = build(refused, os).err();
            assert!(
                matches!(&error, Some(Refusal::Refused(why)) if why.contains(reason)),
                "{error:?}"
            );
        }
        let launching = build(&new, Os::Linux).map_err(|why| format!("{why:?}"))?;
        assert_eq!(launching.program, ssh.to_string_lossy());
        let command = launching.args.last().ok_or("no command")?;
        assert!(command.contains(&new.folder), "{command}");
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
