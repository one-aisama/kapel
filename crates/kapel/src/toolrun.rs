//! Runs an install command of a tool through the run limiter in a thread, journaled as started and ended (R-125, R-010).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kapel_core::core::Core;
use kapel_runs::local::Limiter;
use serde_json::json;

use crate::recover::program_event;

/// Time limit of an install.
const INSTALL_LIMIT: Duration = Duration::from_secs(20 * 60);

/// How many last lines of the output a failed install journals.
const TAIL_LINES: usize = 10;

/// Starts the install `command` of `tool` through `limiter` on this device, in a thread, and gives the thread back.
/// The journal at `core_path` gets `tool_install_started` before and `tool_install_ended` after; no shell is used.
pub fn run_install(core_path: &Path, project: &str, tool: &str, command: &[&str], limiter: &Limiter) -> JoinHandle<()> {
    let core_path: PathBuf = core_path.to_path_buf();
    let (project, tool) = (project.to_owned(), tool.to_owned());
    let words: Vec<String> = limiter
        .prefix
        .iter()
        .cloned()
        .chain(command.iter().map(|w| (*w).to_owned()))
        .collect();
    let env = limiter.env.clone();
    thread::spawn(move || {
        let mut core = match Core::open(&core_path) {
            Ok(core) => core,
            Err(error) => return eprintln!("kapel: the install of {tool} is not journaled: {error:?}"),
        };
        let mut started = program_event(&project, "tool_install_started", None);
        started.data = Some(json!({"tool": tool}));
        drop(core.record(started));
        let (ok, output) = run(&words, &env);
        let mut data = json!({"tool": tool, "ok": ok});
        if !ok {
            let lines: Vec<&str> = output.trim_end().lines().collect();
            data["output"] = json!(lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n"));
        }
        let mut ended = program_event(&project, "tool_install_ended", None);
        ended.data = Some(data);
        drop(core.record(ended));
    })
}

/// Runs the words as one program with its arguments; whether it exited with 0 in time, and its output.
fn run(words: &[String], env: &std::collections::BTreeMap<String, String>) -> (bool, String) {
    let Some((program, args)) = words.split_first() else {
        return (false, "no command".to_owned());
    };
    let spawned = Command::new(program)
        .args(args)
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => return (false, error.to_string()),
    };
    let readers: Vec<JoinHandle<String>> = [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    .map(|mut pipe| {
        thread::spawn(move || {
            let mut text = String::new();
            drop(pipe.read_to_string(&mut text));
            text
        })
    })
    .collect();
    let deadline = Instant::now() + INSTALL_LIMIT;
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            _ => {
                drop(child.kill());
                drop(child.wait());
                break false;
            }
        }
    };
    let output = readers
        .into_iter()
        .filter_map(|r| r.join().ok())
        .collect::<Vec<_>>()
        .join("\n");
    (ok, output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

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

    #[test]
    fn a_green_install_is_journaled_as_started_then_ended_ok() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolrun", "green")?;
        let path = dir.join("j.jsonl");
        let limiter = Limiter {
            prefix: vec!["env".to_owned()],
            ..Limiter::default()
        };
        run_install(&path, "p", "bandit", &["true"], &limiter)
            .join()
            .map_err(|_| "thread")?;
        let events = ended(&path)?;
        assert_eq!(
            events[0],
            ("tool_install_started".to_owned(), json!({"tool": "bandit"}))
        );
        assert_eq!(
            events[1],
            ("tool_install_ended".to_owned(), json!({"tool": "bandit", "ok": true}))
        );
        Ok(())
    }

    #[test]
    fn a_failed_install_journals_the_last_ten_lines() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolrun", "red")?;
        let path = dir.join("j.jsonl");
        let script = "for i in 1 2 3 4 5 6 7 8 9 10 11 12; do echo line$i; done; exit 1";
        run_install(&path, "p", "c8", &["bash", "-c", script], &Limiter::default())
            .join()
            .map_err(|_| "thread")?;
        let events = ended(&path)?;
        assert_eq!(events[1].1["ok"], false);
        let tail = events[1].1["output"].as_str().unwrap_or_default();
        assert!(tail.starts_with("line3\n") && tail.ends_with("line12"), "{tail}");
        Ok(())
    }

    #[test]
    fn the_call_returns_before_the_command_ends() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolrun", "async")?;
        let path = dir.join("j.jsonl");
        let handle = run_install(&path, "p", "eslint", &["sleep", "1"], &Limiter::default());
        assert!(!handle.is_finished());
        handle.join().map_err(|_| "thread")?;
        assert_eq!(ended(&path)?.len(), 2);
        Ok(())
    }
}
