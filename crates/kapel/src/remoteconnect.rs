//! Connects an ssh device: probe, admission of the project and the card in the journal (R-061, R-062, R-073).

use std::time::Duration;

use kapel_core::core::Core;
use kapel_device::{
    ClaudePin, DeviceCard, Mismatch, Probed, SshDevice, Verdict, bare_version, card_from_probe, confirm,
    device_claude_version, missing_for_sessions, parse_ssh_devices, probe_over_ssh,
};
use kapel_wire::device::device_event;
use serde_json::json;

use crate::devjournal::card_data;
use crate::localconfig::local_pin;
use crate::remoteclone::RemoteRepo;

/// The longest one probe step may take.
pub(crate) const STEP: Duration = Duration::from_secs(60);

/// R-062, R-008: the card confirmed against what its device reported, with the Claude Code version its own
/// `[[ssh_device]]` table pins, else the one the local config pins, else the bare version of the probed line. The local
/// device has no table of its own. A missing session program and a card without memory are mismatches too.
pub(crate) fn judge(card: &DeviceCard, probed: &Probed, config_text: &str) -> Result<Verdict, String> {
    let probed_version = probed.claude_version.as_deref().map(bare_version);
    let general = local_pin(config_text, probed_version)?.and_then(|pin| pin.version);
    let own = match card.id.as_str() {
        "local" => None,
        id => device_claude_version(config_text, id).map_err(|error| error.to_string())?,
    };
    let pin = own.or(general);
    // With no version to pin there is no claude either, which is a mismatch of its own.
    let mut found = match confirm(card, probed, &ClaudePin(pin.unwrap_or_default())) {
        Verdict::Confirmed => Vec::new(),
        Verdict::Rejected(found) => found,
    };
    // The one mismatch about memory: a card that states none is not a card a device can be held to.
    if card.memory_mib == 0 {
        found.push(Mismatch::MemoryOverstated);
    }
    for name in missing_for_sessions(card) {
        let mismatch = match name {
            "claude" => Mismatch::ClaudeMissing,
            _ => Mismatch::ProgramMissing(name.to_string()),
        };
        if !found.contains(&mismatch) {
            found.push(mismatch);
        }
    }
    Ok(if found.is_empty() {
        Verdict::Confirmed
    } else {
        Verdict::Rejected(found)
    })
}

/// Probes `device` and journals its card and the verdict; answers the card and the seq of its confirmation.
pub(crate) fn record_probe(
    core: &mut Core,
    config_text: &str,
    device: &SshDevice,
) -> Result<(DeviceCard, u64), String> {
    let device_id = device.id.as_str();
    let probed = probe_over_ssh(&device.target, STEP).map_err(|_| format!("the probe of device {device_id} failed"))?;
    let card = card_from_probe(
        device.id.clone(),
        &probed,
        &device.env_version,
        &device.projects,
        device.kind,
    );
    let verdict = judge(&card, &probed, config_text)?;
    let mut record = |kind, data| {
        let event = device_event(kind, &card.id, data);
        core.record(event)
            .map(|r| r.event().seq)
            .map_err(|error| error.to_string())
    };
    record("device_added", card_data(&card))?;
    if let Verdict::Rejected(found) = verdict {
        let reasons: Vec<String> = found.iter().map(Mismatch::journal_reason).collect();
        record("device_rejected", json!({ "reason": reasons.join(",") }))?;
        let named: Vec<String> = found.iter().map(Mismatch::message).collect();
        return Err(format!("device {device_id} is rejected: {}", named.join(", ")));
    }
    let seq = record("device_confirmed", json!({}))?;
    Ok((card, seq))
}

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
    let (card, _) = record_probe(core, config_text, &device)?;
    Ok(RemoteRepo {
        device,
        os: card.os,
        project: project.to_string(),
    })
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) mod tests {
    use super::*;
    use crate::devpool::DevicePool;
    use kapel_device::parse_probe;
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

    /// The claude line as a real device answers it.
    pub(crate) const CLAUDE_LINE: &str = "echo 'claude_version=2.1.334 (Claude Code)'";

    /// A stand-in ssh and a journal in a temp folder, removed on drop.
    pub(crate) struct Stand(pub(crate) PathBuf);

    impl Stand {
        pub(crate) fn new(name: &str, claude: &str) -> Self {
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

        pub(crate) fn journal(&self) -> Core {
            Core::open(&self.0.join("j.jsonl")).unwrap()
        }
    }

    impl Drop for Stand {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(crate) fn all_kinds(core: &Core) -> Vec<String> {
        core.events_after(0)
            .iter()
            .map(|r| r.event().kind.clone())
            .filter(|kind| kind != "core_started")
            .collect()
    }

    #[test]
    fn a_linux_device_is_confirmed_without_a_configured_pin_and_journaled_with_no_secret() {
        let stand = Stand::new("ok", CLAUDE_LINE);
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
        let stand = Stand::new("closed", CLAUDE_LINE);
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
        assert!(error.contains("Claude Code is not on the device"), "{error}");
        assert_eq!(all_kinds(&core), ["device_added", "device_rejected"]);
    }

    /// Connects a stand-in device that runs claude 2.1.334 under a config that pins `pin`; `own` ends its table.
    fn pinned(name: &str, pin: &str, own: &str) -> (Stand, Core, Result<RemoteRepo, String>) {
        let stand = Stand::new(name, CLAUDE_LINE);
        let mut core = stand.journal();
        let devices = stand.config("'proj-a'", stand.0.join("ssh").to_str().unwrap());
        let config = format!("claude_version = '{pin}'\n{devices}{own}");
        let outcome = connect(&mut core, &config, "dev-a", "proj-a");
        (stand, core, outcome)
    }

    #[test]
    fn a_claude_equal_to_the_configured_pin_is_confirmed() {
        let (_stand, core, outcome) = pinned("pinned", "2.1.334", "");
        assert!(outcome.is_ok());
        assert_eq!(all_kinds(&core), ["device_added", "device_confirmed"]);
        let pool = DevicePool::rebuild(core.events_after(0), "proj-a").pool;
        assert_eq!(pool.in_pool_ids(), ["dev-a"]);
    }

    #[test]
    fn a_claude_other_than_the_configured_pin_is_refused_and_stays_out_of_the_pool() {
        let (_stand, core, outcome) = pinned("unpinned", "2.0.0", "");
        let error = outcome.err().unwrap();
        assert!(error.contains("not the pinned version"), "{error}");
        assert_eq!(all_kinds(&core), ["device_added", "device_rejected"]);
        let last = core.events_after(0).last().unwrap().event();
        assert_eq!(last.data, Some(json!({ "reason": "claude_version_not_pinned" })));
        let text = format!("{error} {:?}", core.events_after(0));
        for secret in ["test-key", "builder", "host.example"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        let pool = DevicePool::rebuild(core.events_after(0), "proj-a").pool;
        assert!(pool.in_pool_ids().is_empty());
    }

    #[test]
    fn the_pin_of_the_device_table_wins_over_the_global_one() {
        let (_stand, core, outcome) = pinned("own", "2.0.0", "claude_version = '2.1.334'\n");
        assert!(outcome.is_ok(), "{:?}", outcome.err());
        assert_eq!(all_kinds(&core), ["device_added", "device_confirmed"]);
        let (_stand, _core, outcome) = pinned("ownother", "2.1.334", "claude_version = '2.0.0'\n");
        let error = outcome.err().unwrap();
        assert!(error.contains("not the pinned version"), "{error}");
    }

    #[test]
    fn the_local_device_is_not_judged_by_a_device_table() {
        let stand = Stand::new("localpin", CLAUDE_LINE);
        let table = stand.config("'proj-a'", "ssh").replace("dev-a", "local");
        let config = format!("claude_version = '2.1.334'\n{table}claude_version = '2.0.0'\n");
        let probe = "os=linux\nos_version=6.1\nmemory_mib=8192\ncores=4\ncpu_model=cpu-x\n\
            program:git=git version 2.50\nprogram:bwrap=bwrap 1.0\nprogram:socat=socat 1.0\n\
            claude_version=2.1.334 (Claude Code)\n";
        let probed = parse_probe(probe).unwrap();
        let id = kapel_device::DeviceId::new("local").unwrap();
        let card = card_from_probe(id, &probed, "0.1", &[], kapel_device::Kind::Own);
        assert_eq!(judge(&card, &probed, &config), Ok(Verdict::Confirmed));
    }

    #[test]
    fn a_card_without_memory_is_rejected() {
        let probe = "os=windows\nos_version=10.0\nmemory_mib=8192\ncores=4\ncpu_model=cpu-y\n\
            program:git=git version 2.50\nclaude_version=2.1.334 (Claude Code)\n";
        let probed = parse_probe(probe).unwrap();
        let id = kapel_device::DeviceId::new("dev-a").unwrap();
        let mut card = card_from_probe(id, &probed, "0.1", &[], kapel_device::Kind::Own);
        assert_eq!(judge(&card, &probed, ""), Ok(Verdict::Confirmed));
        card.memory_mib = 0;
        let rejected = Verdict::Rejected(vec![Mismatch::MemoryOverstated]);
        assert_eq!(judge(&card, &probed, ""), Ok(rejected));
    }
}
