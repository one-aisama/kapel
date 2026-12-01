//! The local device check before the build loop starts (R-057, R-061, R-083).

use kapel_device::card::{DeviceCard, DeviceId, Kind, Os, Processor, session_programs};
use kapel_device::confirm::Verdict;
use kapel_device::fit::{Need, fit_session};
use kapel_device::pool::Pool;
use std::collections::BTreeMap;
use std::process::{Command, Stdio};

/// The keys of the local card's `programs`, in the order the probed commands are given.
const PROGRAMS: [&str; 4] = ["claude", "git", "bwrap", "socat"];

/// Checks that this device can run sessions of the project; `claude` is the command that runs it.
pub fn check_local_device(claude: &str, project: &str) -> Result<(), String> {
    check_commands([claude, "git", "bwrap", "socat"], project)
}

/// The version of a program that starts and exits with success; `None` when it is not present.
fn probe(command: &str, flag: &str) -> Option<String> {
    let output = Command::new(command).arg(flag).stdin(Stdio::null()).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = [output.stdout, output.stderr].map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let mut words = text.iter().flat_map(|t| t.split_whitespace());
    let version = words.find(|w| w.starts_with(|c: char| c.is_ascii_digit()));
    Some(version.unwrap_or("0").to_string())
}

/// Probes the commands, given in the order of `PROGRAMS`, and fits a session to the local card.
fn check_commands(commands: [&str; 4], project: &str) -> Result<(), String> {
    // socat does not know `--version`.
    let flags = ["--version", "--version", "--version", "-V"];
    let programs: BTreeMap<String, String> = PROGRAMS
        .iter()
        .zip(commands.iter().zip(flags))
        .filter_map(|(name, (command, flag))| Some((name.to_string(), probe(command, flag)?)))
        .collect();
    let os = if cfg!(target_os = "macos") {
        Os::Macos
    } else {
        Os::Linux
    };
    let required = ["claude", "git"];
    let missing: Vec<&str> = required
        .iter()
        .chain(session_programs(os))
        .copied()
        .filter(|name| !programs.contains_key(*name))
        .collect();
    let id = DeviceId::new("local").map_err(|e| e.to_string())?;
    let card = DeviceCard {
        id: id.clone(),
        os,
        os_version: "local".to_string(),
        memory_mib: 1,
        processor: Processor {
            cores: 1,
            model: "local".to_string(),
        },
        programs,
        env_version: "local".to_string(),
        projects: vec![project.to_string()],
        kind: Kind::Own,
    };
    let mut pool = Pool::new();
    pool.add(card, 0).map_err(|e| format!("the local device: {e:?}"))?;
    pool.apply_check(&id, Verdict::Confirmed)
        .map_err(|e| format!("the local device: {e:?}"))?;
    let need = Need {
        project: project.to_string(),
        os: None,
        programs: required.map(String::from).to_vec(),
        memory_mib: 0,
        cores: 0,
    };
    match fit_session(&pool, &BTreeMap::new(), &need) {
        Ok(_) => Ok(()),
        Err(reason) => Err(format!(
            "the local device cannot run sessions: {}; missing programs: {}",
            reason.label(),
            missing.join(", ")
        )),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn all_stand_ins_succeeding_pass() {
        assert_eq!(check_commands(["true"; 4], "proj-a"), Ok(()));
    }

    #[test]
    fn a_failing_claude_is_refused_and_named() {
        let refusal = check_commands(["false", "true", "true", "true"], "proj-a");
        let expected = "the local device cannot run sessions: no_device_with_program; missing programs: claude";
        assert_eq!(refusal, Err(expected.to_string()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_socat_is_refused_and_named() {
        let refusal = check_commands(["true", "true", "true", "/missing/socat"], "proj-a");
        let expected = "the local device cannot run sessions: no_device_with_program; missing programs: socat";
        assert_eq!(refusal, Err(expected.to_string()));
    }
}
