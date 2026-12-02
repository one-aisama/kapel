//! The local device check before the build loop starts (R-057, R-061, R-083).

use crate::localos::local_os;
use kapel_device::card::{DeviceCard, DeviceId, Kind, Processor, session_programs};
use kapel_device::confirm::Verdict;
use kapel_device::fit::{Need, fit_session};
use kapel_device::pool::Pool;
use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// The keys of the local card's `programs`, in the order the probed commands are given.
const PROGRAMS: [&str; 4] = ["claude", "git", "bwrap", "socat"];

/// How long one probed program may run.
const PROBE_LIMIT: Duration = Duration::from_secs(30);

/// Checks that this device can run sessions of the project; `claude` is the command that runs it.
/// Returns the version that command showed.
pub fn check_local_device(claude: &str, project: &str) -> Result<String, String> {
    check_commands([claude, "git", "bwrap", "socat"], project, PROBE_LIMIT)
}

/// The version of a program that exits with success within the limit; `None` when it is not present.
fn probe(command: &str, flag: &str, limit: Duration) -> Option<String> {
    let output = run_within(Command::new(command).arg(flag), limit)?;
    let text = output.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let mut words = text.iter().flat_map(|t| t.split_whitespace());
    let version = words.find(|w| w.starts_with(|c: char| c.is_ascii_digit()));
    Some(version.unwrap_or("0").to_string())
}

/// The standard output and error of a command that exits with success within the limit.
pub(crate) fn run_within(command: &mut Command, limit: Duration) -> Option<[Vec<u8>; 2]> {
    let started = Instant::now();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    // Threads drain the pipes, so a large output cannot block the child.
    let output = [drain(child.stdout.take()), drain(child.stderr.take())];
    if !wait_within(&mut child, started, limit)?.success() {
        return None;
    }
    // A process left behind may hold a pipe open: the wait for the output is bounded too.
    Some(output.map(|o| {
        o.recv_timeout(limit.saturating_sub(started.elapsed()))
            .unwrap_or_default()
    }))
}

/// Reads a pipe to its end on a thread of its own and sends the bytes.
fn drain(pipe: Option<impl Read + Send + 'static>) -> Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if pipe.is_some_and(|mut p| p.read_to_end(&mut bytes).is_ok()) {
            // Nobody listens once the probe has given up.
            sender.send(bytes).ok();
        }
    });
    receiver
}

/// The exit status of the child; a child still running at the limit is killed and waited for.
fn wait_within(child: &mut Child, started: Instant, limit: Duration) -> Option<ExitStatus> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if started.elapsed() < limit => thread::sleep(Duration::from_millis(10)),
            _ => {
                // Either call fails only when there is nothing left to stop.
                child.kill().ok();
                child.wait().ok();
                return None;
            }
        }
    }
}

/// Probes the commands, given in the order of `PROGRAMS`, and fits a session to the local card.
fn check_commands(commands: [&str; 4], project: &str, limit: Duration) -> Result<String, String> {
    // socat does not know `--version`.
    let flags = ["--version", "--version", "--version", "-V"];
    let programs: BTreeMap<String, String> = PROGRAMS
        .iter()
        .zip(commands.iter().zip(flags))
        .filter_map(|(name, (command, flag))| Some((name.to_string(), probe(command, flag, limit)?)))
        .collect();
    let os = local_os();
    let required = ["claude", "git"];
    let missing: Vec<&str> = required
        .iter()
        .chain(session_programs(os))
        .copied()
        .filter(|name| !programs.contains_key(*name))
        .collect();
    let id = DeviceId::new("local").map_err(|e| e.to_string())?;
    // A missing claude does not fit the card below.
    let claude = programs.get("claude").cloned().unwrap_or_default();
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
        Ok(_) => Ok(claude),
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
        assert!(check_commands(["true"; 4], "proj-a", PROBE_LIMIT).is_ok());
    }

    #[test]
    fn a_failing_claude_is_refused_and_named() {
        let refusal = check_commands(["false", "true", "true", "true"], "proj-a", PROBE_LIMIT);
        let expected = "the local device cannot run sessions: no_device_with_program; missing programs: claude";
        assert_eq!(refusal, Err(expected.to_string()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_socat_is_refused_and_named() {
        let refusal = check_commands(["true", "true", "true", "/missing/socat"], "proj-a", PROBE_LIMIT);
        let expected = "the local device cannot run sessions: no_device_with_program; missing programs: socat";
        assert_eq!(refusal, Err(expected.to_string()));
    }

    #[test]
    fn a_hanging_claude_is_refused_and_named() -> std::io::Result<()> {
        let path = std::env::temp_dir().join(format!("kapel-devcheck-hang-{}", std::process::id()));
        // A child writes the script: a writer open here could be inherited by a parallel spawn
        // and make the script busy.
        let script = r#"printf '#!/bin/sh\nexec sleep 30\n' > "$1" && chmod +x "$1""#;
        let written = Command::new("sh").args(["-c", script, "sh"]).arg(&path).status()?;
        assert!(written.success());
        let stand_in = path.to_string_lossy();
        let started = Instant::now();
        let limit = Duration::from_millis(800);
        let refusal = check_commands([&stand_in, "true", "true", "true"], "proj-a", limit);
        let elapsed = started.elapsed();
        std::fs::remove_file(&path)?;
        let expected = "the local device cannot run sessions: no_device_with_program; missing programs: claude";
        assert_eq!(refusal, Err(expected.to_string()));
        assert!(elapsed >= limit && elapsed < Duration::from_secs(5), "{elapsed:?}");
        Ok(())
    }
}
