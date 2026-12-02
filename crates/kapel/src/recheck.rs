//! The check a returned device has to pass on itself before it is back in the pool (R-062, R-063).

use std::time::Duration;

use kapel_device::{DeviceCard, Mismatch, SshDevice, card_from_probe, missing_for_sessions, probe_over_ssh};
use serde_json::Value;

use crate::devcheck::check_local_device;
use crate::devjournal::card_data;
use crate::devreturn::Recheck;
use crate::localconfig::{local_config_text, local_pin};
use crate::wire_devices::local_device_data;

/// The longest one probe step may take.
const STEP: Duration = Duration::from_secs(60);

/// Checks the ssh devices of the local config and the local device again.
pub struct Rechecker {
    pub devices: Vec<SshDevice>,
    pub claude: String,
    pub project: String,
}

impl Recheck for Rechecker {
    fn recheck(&mut self, card: &DeviceCard) -> Option<Result<Value, String>> {
        if card.id.as_str() == "local" {
            return Some(self.local());
        }
        let device = self.devices.iter().find(|device| device.id == card.id)?;
        let probed = probe_over_ssh(&device.target, STEP).ok()?;
        let now = card_from_probe(
            device.id.clone(),
            &probed,
            &device.env_version,
            &device.projects,
            device.kind,
        );
        Some(against(card, &now))
    }
}

impl Rechecker {
    fn local(&self) -> Result<Value, String> {
        // The errors of the config name its path or quote its lines, so they are not passed on.
        let unreadable = |_| "the local config cannot be read".to_string();
        let config = local_config_text(&|name| std::env::var(name).ok()).map_err(unreadable)?;
        local_pin(&config, None).map_err(unreadable)?;
        // The checked card is not recorded, so it needs no environment version.
        check_local_device(&self.claude, &self.project, "", &config)?.accepted()?;
        Ok(local_device_data())
    }
}

/// The data of the card probed `now`, unless it falls short of the `recorded` one.
fn against(recorded: &DeviceCard, now: &DeviceCard) -> Result<Value, String> {
    let mut found = Vec::new();
    if now.os != recorded.os {
        found.push(Mismatch::OsDiffers);
    }
    if now.memory_mib < recorded.memory_mib {
        found.push(Mismatch::MemoryOverstated);
    }
    if now.processor.cores < recorded.processor.cores {
        found.push(Mismatch::CoresOverstated);
    }
    found.extend(missing_for_sessions(now).into_iter().map(|name| match name {
        "claude" => Mismatch::ClaudeMissing,
        _ => Mismatch::ProgramMissing(name.to_string()),
    }));
    if found.is_empty() {
        return Ok(card_data(now));
    }
    let reasons: Vec<String> = found.iter().map(Mismatch::journal_reason).collect();
    Err(reasons.join(","))
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use kapel_device::{parse_devices, parse_ssh_devices};
    use std::process::Command;

    /// Canned answers of a Linux device with 8192 MiB and 4 cores.
    const CANNED: &str = r#"#!/bin/sh
for last; do :; done
case "$last" in
*os_version*) echo os=linux; echo os_version=6.1;;
*MemTotal*) echo memory_mib=8192;;
*nproc*) echo cores=4; echo cpu_model=cpu-x;;
*claude_version*) echo claude_version=2.1.0;;
*program:*) name=${last#*program:}; name=${name%%=*}; echo "program:$name=$name 1.0";;
esac"#;

    /// What the check of device `a` says over the stand-in ssh when its card records `memory` MiB.
    fn recheck_with(name: &str, memory: u64) -> Option<Result<Value, String>> {
        let folder = std::env::temp_dir().join(format!("kapel-recheck-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let ssh = folder.join("ssh");
        // A child sh writes the script, so this process never holds it open for writing.
        let write = r#"printf '%s\n' "$2" > "$1" && chmod +x "$1""#;
        let mut sh = Command::new("sh");
        let status = sh.args(["-c", write, "sh"]).arg(&ssh).arg(CANNED).status().unwrap();
        assert!(status.success());
        let config = format!(
            "[[ssh_device]]\nid = 'a'\nuser = 'builder'\naddress = 'host.example'\nkey = '{}'\nssh = '{}'\n\
             root = '/work'\nprojects = ['p']\nenv_version = '0.1'\n",
            folder.join("test-key").display(),
            ssh.display()
        );
        let card = format!(
            "[[device]]\nid = 'a'\nos = 'linux'\nos_version = '6.1'\nmemory_mib = {memory}\n\
             env_version = '0.1'\nprojects = ['p']\nkind = 'own'\n\
             [device.processor]\ncores = 4\nmodel = 'cpu-x'\n[device.programs]\n"
        );
        let mut check = Rechecker {
            devices: parse_ssh_devices(&config).unwrap(),
            claude: "claude".to_string(),
            project: "p".to_string(),
        };
        let said = check.recheck(&parse_devices(&card).unwrap()[0]);
        std::fs::remove_dir_all(&folder).unwrap();
        said
    }

    #[test]
    fn a_device_that_reports_as_recorded_passes() {
        let data = recheck_with("same", 8192).unwrap().unwrap();
        assert_eq!((&data["memory_mib"], &data["cores"]), (&8192.into(), &4.into()));
        assert_eq!(
            (&data["os"], &data["programs"]["claude"]),
            (&"linux".into(), &"2.1.0".into())
        );
    }

    #[test]
    fn a_device_that_reports_less_memory_than_its_card_is_refused() {
        let said = recheck_with("less", 16384);
        assert_eq!(said, Some(Err("memory_overstated".to_string())));
    }
}
