//! Runs an install command of a tool through the run limiter in a thread, journaled as started and ended (R-125, R-010).

use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kapel_core::core::Core;
use kapel_runs::local::Limiter;
use serde_json::json;

use crate::recover::program_event;

/// Time limit of an install.
const INSTALL_LIMIT: Duration = Duration::from_secs(20 * 60);

/// How long the output is waited for after the command has ended or was killed.
const OUTPUT_WAIT: Duration = Duration::from_secs(5);

/// How many last lines of the output a failed install journals.
const TAIL_LINES: usize = 10;

/// The journal write of `tool_install_ended`; the core that owns the journal runs it.
pub type Ended = Box<dyn FnOnce(&mut Core) + Send>;

/// Journals `tool_install_started` in `core`, then runs the install `command` of `tool` through `limiter` on this
/// device in a thread. The thread gives back the `tool_install_ended` write for the core to run; no shell is used.
pub fn run_install(
    core: &mut Core,
    project: &str,
    tool: &str,
    command: &[&str],
    limiter: &Limiter,
) -> JoinHandle<Ended> {
    let mut started = program_event(project, "tool_install_started", None);
    started.data = Some(json!({"tool": tool}));
    drop(core.record(started));
    let (project, tool) = (project.to_owned(), tool.to_owned());
    let words: Vec<String> = limiter
        .prefix
        .iter()
        .cloned()
        .chain(command.iter().map(|w| (*w).to_owned()))
        .collect();
    let env = limiter.env.clone();
    thread::spawn(move || {
        let (ok, output) = run(&words, &env);
        let mut data = json!({"tool": tool, "ok": ok});
        if !ok {
            let lines: Vec<&str> = output.trim_end().lines().collect();
            data["output"] = json!(lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n"));
        }
        let mut ended = program_event(&project, "tool_install_ended", None);
        ended.data = Some(data);
        Box::new(move |core: &mut Core| drop(core.record(ended))) as Ended
    })
}

/// Runs the words as one program in its own process group; whether it exited with 0 in time, and its output.
fn run(words: &[String], env: &BTreeMap<String, String>) -> (bool, String) {
    let Some((program, args)) = words.split_first() else {
        return (false, "no command".to_owned());
    };
    let Ok((mut reader, writer)) = std::io::pipe() else {
        return (false, "no pipe".to_owned());
    };
    let Ok(writer_err) = writer.try_clone() else {
        return (false, "no pipe".to_owned());
    };
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(env)
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(writer_err);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return (false, error.to_string()),
    };
    // The command holds the write ends; dropping it lets the reader see the end.
    drop(command);
    let (sender, received) = mpsc::channel();
    // One pipe for both streams: the text keeps the order of the real output.
    thread::spawn(move || {
        let mut text = String::new();
        drop(reader.read_to_string(&mut text));
        drop(sender.send(text));
    });
    let deadline = Instant::now() + INSTALL_LIMIT;
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            _ => {
                // The whole group: a child of the installer could hold the pipes open.
                drop(
                    Command::new("kill")
                        .args(["-KILL", "--", &format!("-{}", child.id())])
                        .status(),
                );
                drop(child.kill());
                drop(child.wait());
                break false;
            }
        }
    };
    let end = Instant::now() + OUTPUT_WAIT;
    let output = received
        .recv_timeout(end.saturating_duration_since(Instant::now()))
        .unwrap_or_default();
    (ok, output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use std::path::Path;

    type Res = Result<(), Box<dyn std::error::Error>>;

    fn ended(path: &Path) -> Result<Vec<(String, serde_json::Value)>, Box<dyn std::error::Error>> {
        let events = kapel_journal::read_all(path)?.events;
        let own = events
            .iter()
            .map(|r| r.event())
            .filter(|e| e.kind.starts_with("tool_install_"));
        Ok(own
            .map(|e| (e.kind.clone(), e.data.clone().unwrap_or_default()))
            .collect())
    }

    fn install(path: &Path, tool: &str, command: &[&str], limiter: &Limiter) -> Res {
        let mut core = Core::open(path)?;
        let handle = run_install(&mut core, "p", tool, command, limiter);
        handle.join().map_err(|_| "thread")?(&mut core);
        Ok(())
    }

    #[test]
    fn a_green_install_is_journaled_as_started_then_ended_ok() -> Res {
        let dir = TestDir::new("kapel-toolrun", "green")?;
        let path = dir.join("j.jsonl");
        let (prefix, command): (Vec<String>, &[&str]) = if cfg!(windows) {
            (Vec::new(), &["cmd", "/C", "exit 0"])
        } else {
            (vec!["env".to_owned()], &["true"])
        };
        let limiter = Limiter {
            prefix,
            ..Limiter::default()
        };
        install(&path, "bandit", command, &limiter)?;
        let events = ended(&path)?;
        assert_eq!(events[0].0, "tool_install_started");
        assert_eq!(events[1].1, json!({"tool": "bandit", "ok": true}));
        Ok(())
    }

    #[test]
    fn a_failed_install_journals_the_last_ten_lines() -> Res {
        let dir = TestDir::new("kapel-toolrun", "red")?;
        let path = dir.join("j.jsonl");
        let script = "for i in 1 2 3 4 5 6 7 8 9 10 11 12; do echo line$i; done; exit 1";
        let echoes: Vec<String> = (1..=12).map(|n| format!("echo line{n}")).collect();
        let win = format!("{} & exit 1", echoes.join(" & "));
        let command: &[&str] = if cfg!(windows) {
            &["cmd", "/C", &win]
        } else {
            &["bash", "-c", script]
        };
        install(&path, "c8", command, &Limiter::default())?;
        let events = ended(&path)?;
        assert_eq!(events[1].1["ok"], false);
        let tail = events[1].1["output"].as_str().unwrap_or_default();
        assert!(tail.starts_with("line3\n") && tail.ends_with("line12"), "{tail}");
        Ok(())
    }

    #[test]
    fn the_call_returns_before_the_command_ends_and_the_journal_stays_whole() -> Res {
        let dir = TestDir::new("kapel-toolrun", "async")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let handle = run_install(&mut core, "p", "eslint", &["sleep", "1"], &Limiter::default());
        assert!(!handle.is_finished());
        drop(core.record(program_event("p", "during", None)));
        handle.join().map_err(|_| "thread")?(&mut core);
        drop(core.record(program_event("p", "after", None)));
        let events = kapel_journal::read_all(&path)?.events;
        let kinds: Vec<&str> = events.iter().map(|r| r.event().kind.as_str()).collect();
        assert_eq!(kinds.iter().filter(|k| **k == "core_started").count(), 1, "{kinds:?}");
        assert_eq!(ended(&path)?.len(), 2);
        Ok(())
    }
}
