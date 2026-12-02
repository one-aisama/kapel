//! Connects an ssh device: probe, admission of the project and the card in the journal (R-061, R-062, R-073).

use std::time::Duration;

use kapel_core::core::Core;
use kapel_device::{Kind, card_from_probe, missing_for_sessions, parse_ssh_devices, probe_over_ssh};
use kapel_wire::device::device_event;
use serde_json::json;

use crate::remoteclone::RemoteRepo;

/// The longest one probe step may take.
const STEP: Duration = Duration::from_secs(60);

/// Probes the device `device_id` of the config for `project` and journals the outcome.
/// The journal and the errors never hold the key, the user or the address.
pub fn connect(core: &mut Core, config_text: &str, device_id: &str, project: &str) -> Result<RemoteRepo, String> {
    let devices = parse_ssh_devices(config_text).map_err(|error| error.to_string())?;
    let device = devices
        .into_iter()
        .find(|device| device.id.as_str() == device_id)
        .ok_or_else(|| format!("no ssh device {device_id}"))?;
    if !device.projects.iter().any(|admitted| admitted == project) {
        return Err(format!("project {project} is not admitted to device {device_id}"));
    }
    let probed = probe_over_ssh(&device.target, STEP).map_err(|_| format!("the probe of device {device_id} failed"))?;
    let card = card_from_probe(
        device.id.clone(),
        &probed,
        &device.env_version,
        &device.projects,
        device.kind,
    );
    let missing = missing_for_sessions(&card);
    if !missing.is_empty() || card.memory_mib == 0 {
        let reason = format!(
            "missing programs: {}; memory {} MiB",
            missing.join(", "),
            card.memory_mib
        );
        let event = device_event("device_rejected", &card.id, json!({ "reason": reason }));
        core.record(event).map_err(|error| error.to_string())?;
        return Err(format!("device {device_id} is rejected: {reason}"));
    }
    let data = json!({
        "os": format!("{:?}", card.os).to_lowercase(),
        "os_version": card.os_version,
        "memory_mib": card.memory_mib,
        "cores": card.processor.cores,
        "cpu_model": card.processor.model,
        "programs": card.programs,
        "env_version": card.env_version,
        "projects": card.projects,
        "kind": if card.kind == Kind::Cloud { "cloud" } else { "own" },
    });
    for (kind, data) in [("device_added", data), ("device_confirmed", json!({}))] {
        core.record(device_event(kind, &card.id, data))
            .map_err(|error| error.to_string())?;
    }
    Ok(RemoteRepo {
        device,
        os: card.os,
        project: project.to_string(),
    })
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::process::Command;

    /// Canned answers of a Linux device; `CLAUDE` stands for the claude line.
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
            let folder = std::env::temp_dir().join(format!("kapel-connect-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            // A child sh writes the script, so this process never holds it open for writing.
            let body = CANNED.replace("CLAUDE", claude);
            let script = format!("#!/bin/sh\nfor last; do :; done\n{body}");
            let write = r#"printf '%s\n' "$2" > "$1" && chmod +x "$1""#;
            let mut sh = Command::new("sh");
            let status = sh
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
                "[[ssh_device]]\nid = 'dev-a'\nuser = 'builder'\naddress = 'host.example'\nkey = '{}'\nssh = '{ssh}'\n\
                 root = '/work'\nprojects = [{projects}]\nenv_version = '0.1'\nkind = 'cloud'\n",
                self.0.join("test-key").display()
            )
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

    fn all_kinds(core: &Core) -> Vec<String> {
        core.events_after(0)
            .iter()
            .map(|r| r.event().kind.clone())
            .filter(|kind| kind != "core_started")
            .collect()
    }

    #[test]
    fn a_linux_device_is_journaled_with_its_card_and_no_secret() {
        let stand = Stand::new("ok", "echo claude_version=2.1.0");
        let mut core = stand.journal();
        let config = stand.config("'proj-a'", stand.0.join("ssh").to_str().unwrap());
        let repo = connect(&mut core, &config, "dev-a", "proj-a").unwrap();
        assert_eq!(repo.project, "proj-a");
        assert_eq!(all_kinds(&core), ["device_added", "device_confirmed"]);
        let text = format!("{:?}", core.events_after(0));
        for wanted in ["cpu-x", "8192", "cloud", "claude", "proj-a"] {
            assert!(text.contains(wanted), "{wanted} in {text}");
        }
        for secret in ["test-key", "builder", "host.example"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }

    #[test]
    fn a_project_not_admitted_records_nothing_and_runs_no_ssh() {
        let stand = Stand::new("closed", "echo claude_version=2.1.0");
        let mut core = stand.journal();
        let config = stand.config("'proj-b'", "/nonexistent/ssh");
        let error = connect(&mut core, &config, "dev-a", "proj-a").unwrap_err();
        assert!(error.contains("not admitted"), "{error}");
        assert!(all_kinds(&core).is_empty());
    }

    #[test]
    fn a_missing_claude_is_rejected() {
        let stand = Stand::new("noclaude", ":");
        let mut core = stand.journal();
        let config = stand.config("'proj-a'", stand.0.join("ssh").to_str().unwrap());
        let error = connect(&mut core, &config, "dev-a", "proj-a").unwrap_err();
        assert!(error.contains("claude"), "{error}");
        assert_eq!(all_kinds(&core), ["device_rejected"]);
    }
}
