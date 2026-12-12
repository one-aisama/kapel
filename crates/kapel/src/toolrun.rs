//! Runs an install command of a tool through the run limiter in a thread, journaled as started and ended (R-125, R-010).

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kapel_core::core::Core;
use kapel_runs::envrunners;
use kapel_runs::local::Limiter;
use kapel_runs::store::ProjectStore;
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

/// Journals the install of `tool` that needs no command: the runner is added to the gate environment of `project`,
/// the `deps` folder of its store under `data_home`, and both events are journaled at once.
pub fn want_runner(core: &mut Core, data_home: &Path, project: &str, tool: &str) {
    let mut started = program_event(project, "tool_install_started", None);
    started.data = Some(json!({"tool": tool}));
    drop(core.record(started));
    let wanted = ProjectStore::new(data_home, project.as_ref())
        .ok_or_else(|| "no store for the project".to_owned())
        .and_then(|store| envrunners::want(&store.root().join("deps"), tool));
    let mut data = json!({"tool": tool, "ok": wanted.is_ok()});
    if let Err(error) = wanted {
        data["output"] = json!(error);
    }
    let mut ended = program_event(project, "tool_install_ended", None);
    ended.data = Some(data);
    drop(core.record(ended));
}

/// Ends as failed every install of `project` the core lost: its `tool_install_started` has no later end.
/// Run once at the start, when no install thread of this core can be running.
pub(crate) fn end_lost_installs(core: &mut Core, project: &str) {
    let mut seen: Vec<String> = Vec::new();
    let mut lost: Vec<String> = Vec::new();
    for event in core.events_after(0).iter().rev().map(|r| r.event()) {
        let kind = event.kind.as_str();
        if event.project != project || !matches!(kind, "tool_install_started" | "tool_install_ended") {
            continue;
        }
        let Some(tool) = event.data.as_ref().and_then(|d| d["tool"].as_str()) else {
            continue;
        };
        if !seen.iter().any(|t| t == tool) {
            seen.push(tool.to_owned());
            if kind == "tool_install_started" {
                lost.push(tool.to_owned());
            }
        }
    }
    for tool in lost {
        let mut ended = program_event(project, "tool_install_ended", None);
        ended.data = Some(json!({"tool": tool, "ok": false, "output": "the core stopped during the install"}));
        drop(core.record(ended));
    }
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
    use kapel_journal::KAPEL_WIDE;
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

    fn event(core: &mut Core, project: &str, kind: &str, tool: &str, unit: Option<&str>) -> Res {
        let mut e = program_event(project, kind, unit);
        e.data = Some(json!({"tool": tool, "item_id": format!("tool/p/{tool}")}));
        core.record(e)?;
        Ok(())
    }

    #[test]
    fn a_lost_install_is_ended_as_failed_once() -> Res {
        let dir = TestDir::new("kapel-toolrun", "lost")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        event(&mut core, "p", "gate_tool_missing", "zip", Some("U-1"))?;
        event(&mut core, KAPEL_WIDE, "inbox_item_answered", "zip", None)?;
        event(&mut core, "p", "tool_install_started", "zip", None)?;
        event(&mut core, "p", "tool_install_started", "tar", None)?;
        event(&mut core, "p", "tool_install_ended", "tar", None)?;
        event(&mut core, "q", "tool_install_started", "zip", None)?;
        assert!(!crate::toolregate::answered(core.events_after(0), "p", "U-1"));
        end_lost_installs(&mut core, "p");
        end_lost_installs(&mut core, "p");
        let all: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
        let ends: Vec<_> = all.iter().filter(|e| e.kind == "tool_install_ended").collect();
        assert_eq!(ends.len(), 2, "tar's own end and one new");
        let data = ends[1].data.clone().unwrap_or_default();
        assert_eq!(data["tool"], "zip");
        assert_eq!(data["ok"], false);
        assert_eq!(data["output"], "the core stopped during the install");
        assert!(crate::toolregate::answered(core.events_after(0), "p", "U-1"));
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
    fn a_runner_without_a_command_is_wanted_and_journaled() -> Res {
        let dir = TestDir::new("kapel-toolrun", "want")?;
        let path = dir.join("j.jsonl");
        let data = dir.join("data");
        let mut core = Core::open(&path)?;
        want_runner(&mut core, &data, "p", "pytest");
        want_runner(&mut core, &data, "p", "nonesuch");
        assert_eq!(kapel_env::toolneed::install_command("setuptools"), Some(&[][..]));
        want_runner(&mut core, &data, "p", "setuptools");
        let store = ProjectStore::new(&data, "p".as_ref()).ok_or("no store")?;
        assert_eq!(envrunners::wanted(&store.root().join("deps")), ["pytest", "setuptools"]);
        let events = ended(&path)?;
        assert_eq!(events[0].0, "tool_install_started");
        assert_eq!(events[1].1, json!({"tool": "pytest", "ok": true}));
        assert_eq!(events[3].1["ok"], false);
        Ok(())
    }

    #[test]
    fn a_failed_install_journals_the_last_ten_lines() -> Res {
        let dir = TestDir::new("kapel-toolrun", "red")?;
        let path = dir.join("j.jsonl");
        let script = "for i in 1 2 3 4 5 6 7 8 9 10 11 12; do echo line$i; done; exit 1";
        let win = (1..=12).map(|n| format!("echo line{n}&")).collect::<String>() + "exit 1";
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
