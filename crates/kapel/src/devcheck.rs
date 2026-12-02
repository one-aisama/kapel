//! The local device check before the build loop starts (R-008, R-062, R-083).

use crate::devprobe::probe_this_device;
use crate::localconfig::local_pin;
use kapel_device::card::{DeviceCard, DeviceId, Kind};
use kapel_device::confirm::{ClaudePin, Mismatch, Verdict, confirm};
use kapel_device::probecard::{card_from_probe, missing_for_sessions};
use std::io::Read;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// The keys of the local card's `programs`, in the order the probed commands are given.
const PROGRAMS: [&str; 4] = ["claude", "git", "bwrap", "socat"];

/// How long one probe of the check may run: a step of the device probe or a program.
const PROBE_LIMIT: Duration = Duration::from_secs(30);

/// What the check of the local device found.
pub struct LocalCheck {
    /// The version the claude command showed; None when it is not present.
    pub claude_version: Option<String>,
    pub card: DeviceCard,
    pub verdict: Verdict,
}

impl LocalCheck {
    /// A rejected card is an error that names the mismatches and the missing programs.
    pub fn accepted(&self) -> Result<(), String> {
        let Verdict::Rejected(found) = &self.verdict else {
            return Ok(());
        };
        let found: Vec<String> = found.iter().map(Mismatch::message).collect();
        Err(format!(
            "the local device cannot run sessions: {}; missing programs: {}",
            found.join(", "),
            missing_for_sessions(&self.card).join(", ")
        ))
    }
}

/// Checks on this device itself that it can run sessions of the project; `claude` is the command that runs it.
pub fn check_local_device(claude: &str, project: &str, env_version: &str, config: &str) -> Result<LocalCheck, String> {
    let commands = [claude, "git", "bwrap", "socat"];
    check_commands(commands, project, env_version, config, PROBE_LIMIT)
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

/// Probes this device and the commands, given in the order of `PROGRAMS`, and confirms the card they give.
fn check_commands(
    commands: [&str; 4],
    project: &str,
    env_version: &str,
    config: &str,
    limit: Duration,
) -> Result<LocalCheck, String> {
    let mut probed = probe_this_device(limit)?;
    // socat does not know `--version`.
    let flags = ["--version", "--version", "--version", "-V"];
    probed.programs = PROGRAMS
        .iter()
        .zip(commands.iter().zip(flags))
        .filter_map(|(name, (command, flag))| Some((name.to_string(), probe(command, flag, limit)?)))
        .collect();
    probed.claude_version = probed.programs.remove("claude");
    let id = DeviceId::new("local").map_err(|e| e.to_string())?;
    let card = card_from_probe(id, &probed, env_version, &[project.to_string()], Kind::Own);
    let pin = local_pin(config, probed.claude_version.clone())?.and_then(|pin| pin.version);
    // With no version to pin there is no claude either, which is a mismatch of its own.
    let mut found = match confirm(&card, &probed, &ClaudePin(pin.unwrap_or_default())) {
        Verdict::Confirmed => Vec::new(),
        Verdict::Rejected(found) => found,
    };
    for name in missing_for_sessions(&card) {
        let mismatch = match name {
            "claude" => Mismatch::ClaudeMissing,
            _ => Mismatch::ProgramMissing(name.to_string()),
        };
        if !found.contains(&mismatch) {
            found.push(mismatch);
        }
    }
    let verdict = if found.is_empty() {
        Verdict::Confirmed
    } else {
        Verdict::Rejected(found)
    };
    Ok(LocalCheck {
        claude_version: probed.claude_version,
        card,
        verdict,
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::devjournal::record_local_check;
    use crate::devpool::DevicePool;
    use kapel_core::core::Core;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    /// A temp folder that is removed when the test ends, also by a failed assert.
    struct TempFolder(PathBuf);

    impl Drop for TempFolder {
        fn drop(&mut self) {
            // A folder that cannot be removed is cleared by the next run with this process id.
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn check(commands: [&str; 4], config: &str) -> Result<LocalCheck, String> {
        check_commands(commands, "proj-a", "3", config, PROBE_LIMIT)
    }

    #[test]
    fn all_stand_ins_succeeding_give_a_confirmed_card_of_this_device() -> Result<(), String> {
        let found = check(["true"; 4], "")?;
        assert_eq!((&found.verdict, found.accepted()), (&Verdict::Confirmed, Ok(())));
        let card = found.card;
        assert!(card.memory_mib > 1 && card.processor.cores > 0, "{card:?}");
        assert_eq!((card.env_version.as_str(), card.kind), ("3", Kind::Own));
        assert_eq!(card.projects, ["proj-a"]);
        assert!(found.claude_version.is_some());
        Ok(())
    }

    #[test]
    fn a_claude_other_than_the_configured_pin_is_rejected() -> Result<(), String> {
        let found = check(["true"; 4], "claude_version = \"0.0.0-other\"")?;
        assert_eq!(found.verdict, Verdict::Rejected(vec![Mismatch::ClaudeVersionNotPinned]));
        Ok(())
    }

    #[test]
    fn a_failing_claude_and_a_missing_socat_are_rejected_and_named() -> Result<(), String> {
        let found = check(["false", "true", "true", "/missing/socat"], "")?;
        let socat = Mismatch::ProgramMissing("socat".to_string());
        assert_eq!(found.verdict, Verdict::Rejected(vec![Mismatch::ClaudeMissing, socat]));
        let expected = "the local device cannot run sessions: Claude Code is not on the device, \
            program socat is not on the device; missing programs: claude, socat";
        assert_eq!(found.accepted(), Err(expected.to_string()));
        Ok(())
    }

    #[test]
    fn a_rejected_outcome_in_the_journal_keeps_local_out_of_the_pool() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-devcheck-journal-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        std::fs::create_dir_all(&dir)?;
        let folder = TempFolder(dir);
        let mut core = Core::open(&folder.0.join("journal.jsonl"))?;
        let found = check(["false", "true", "true", "true"], "")?;
        record_local_check(&mut core, &found.card, &found.verdict)?;
        let views = DevicePool::rebuild(core.events_after(0), "proj-a").views(&BTreeMap::new());
        assert!(views.is_empty());
        let events = core.events_after(0).iter().map(|r| r.event());
        let rejected: Vec<_> = events
            .filter(|e| e.kind == "device_rejected")
            .map(|e| (e.device.as_deref(), e.data.clone()))
            .collect();
        assert_eq!(rejected, [(Some("local"), Some(json!({"reason": "claude_missing"})))]);
        Ok(())
    }

    #[test]
    fn the_limit_of_the_check_bounds_the_device_probe() {
        let refusal = check_commands(["true"; 4], "proj-a", "3", "", Duration::ZERO).err();
        let expected = "device probe, step os: ran over the time limit";
        assert_eq!(refusal.as_deref(), Some(expected));
    }

    #[test]
    fn a_hanging_claude_is_refused_and_named() -> Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-devcheck-hang-{}", std::process::id()));
        // A child writes the script: a writer open here could be inherited by a parallel spawn
        // and make the script busy.
        let script = r#"printf '#!/bin/sh\nexec sleep 30\n' > "$1" && chmod +x "$1""#;
        let written = Command::new("sh").args(["-c", script, "sh"]).arg(&path).status()?;
        assert!(written.success());
        let stand_in = path.to_string_lossy();
        let started = Instant::now();
        let limit = Duration::from_secs(3);
        let found = check_commands([&stand_in, "true", "true", "true"], "proj-a", "3", "", limit);
        let elapsed = started.elapsed();
        std::fs::remove_file(&path)?;
        assert_eq!(found?.verdict, Verdict::Rejected(vec![Mismatch::ClaudeMissing]));
        assert!(elapsed >= limit && elapsed < Duration::from_secs(20), "{elapsed:?}");
        Ok(())
    }
}
