//! The owner's device commands: connect an ssh device and list the configured ones (R-061, R-073).

use kapel_core::core::Core;
use kapel_device::{Kind, parse_ssh_devices};

use crate::remoteconnect::connect;

/// Connects the device and answers in one line: id, os, memory, own or cloud; no key, user or address.
/// Kapel never starts a cloud device: connecting only probes it and journals the card.
pub fn connect_device(core: &mut Core, config_text: &str, device_id: &str, project: &str) -> Result<String, String> {
    let repo = connect(core, config_text, device_id, project)?;
    let memory = core
        .events_after(0)
        .iter()
        .rev()
        .map(|recorded| recorded.event())
        .find(|event| event.kind == "device_added" && event.device.as_deref() == Some(device_id))
        .and_then(|event| event.data.as_ref()?.get("memory_mib")?.as_u64())
        .unwrap_or(0);
    let os = format!("{:?}", repo.os).to_lowercase();
    Ok(format!("{device_id} {os} {memory} MiB {}", kind_name(repo.device.kind)))
}

/// The ssh devices of the local config as lines `id kind projects`.
pub fn list_devices(config_text: &str) -> Result<Vec<String>, String> {
    let devices = parse_ssh_devices(config_text).map_err(|error| error.to_string())?;
    Ok(devices
        .iter()
        .map(|device| {
            format!(
                "{} {} {}",
                device.id.as_str(),
                kind_name(device.kind),
                device.projects.join(",")
            )
        })
        .collect())
}

fn kind_name(kind: Kind) -> &'static str {
    if kind == Kind::Cloud { "cloud" } else { "own" }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    /// A stand-in ssh answering like a Linux device; `CLAUDE` stands for the claude line.
    const CANNED: &str = r#"case "$last" in
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) CLAUDE;;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
esac"#;

    /// A stand-in ssh and a journal in a temp folder, removed on drop.
    struct Stand(PathBuf);

    impl Stand {
        fn new(name: &str, claude: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("kapel-localdevices-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            let script = format!("#!/bin/sh\nfor last; do :; done\n{}", CANNED.replace("CLAUDE", claude));
            let write = r#"printf '%s\n' "$2" > "$1" && chmod +x "$1""#;
            let status = Command::new("sh")
                .args(["-c", write, "sh"])
                .arg(folder.join("ssh"))
                .arg(script)
                .status()
                .unwrap();
            assert!(status.success());
            Self(folder)
        }

        fn config(&self, projects: &str, ssh: &str) -> String {
            format!(
                "[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\nkey = '/k/test-key'\n\
                 ssh = '{ssh}'\nroot = '/work'\nprojects = [{projects}]\nenv_version = '0.1'\nkind = 'cloud'\n"
            )
        }

        fn ssh(&self) -> String {
            self.0.join("ssh").to_str().unwrap().to_string()
        }

        fn journal(&self) -> Core {
            Core::open(&self.0.join("j.jsonl")).unwrap()
        }
    }

    impl Drop for Stand {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn kinds(core: &Core) -> Vec<String> {
        let all = core.events_after(0).iter();
        all.map(|r| r.event().kind.clone())
            .filter(|kind| kind != "core_started")
            .collect()
    }

    #[test]
    fn a_connected_cloud_device_is_marked_cloud_and_only_card_events_are_written() {
        let stand = Stand::new("ok", "echo 'claude_version=2.1.0 (Claude Code)'");
        let mut core = stand.journal();
        let config = stand.config("'proj-a'", &stand.ssh());
        let answer = connect_device(&mut core, &config, "dev-a", "proj-a").unwrap();
        assert_eq!(answer, "dev-a linux 8192 MiB cloud");
        assert_eq!(kinds(&core), ["device_added", "device_confirmed"]);
        let added = core
            .events_after(0)
            .iter()
            .find(|r| r.event().kind == "device_added")
            .unwrap();
        let data = added.event().data.clone().unwrap();
        assert_eq!(data["kind"], "cloud");
        assert_eq!(list_devices(&config).unwrap(), ["dev-a cloud proj-a"]);
        for secret in ["test-key", "builder", "host.example"] {
            assert!(!answer.contains(secret) && !format!("{:?}", core.events_after(0)).contains(secret));
        }
    }

    #[test]
    fn a_project_not_admitted_is_refused_before_any_ssh() {
        let stand = Stand::new("closed", "echo 'claude_version=2.1.0 (Claude Code)'");
        let mut core = stand.journal();
        let config = stand.config("'proj-b'", "/nonexistent/ssh");
        let error = connect_device(&mut core, &config, "dev-a", "proj-a").unwrap_err();
        assert!(error.contains("not admitted"), "{error}");
        assert!(kinds(&core).is_empty());
    }

    #[test]
    fn a_rejected_card_is_journaled_and_refused() {
        let stand = Stand::new("noclaude", ":");
        let mut core = stand.journal();
        let config = stand.config("'proj-a'", &stand.ssh());
        let error = connect_device(&mut core, &config, "dev-a", "proj-a").unwrap_err();
        assert!(error.contains("rejected"), "{error}");
        assert_eq!(kinds(&core), ["device_added", "device_rejected"]);
    }
}
