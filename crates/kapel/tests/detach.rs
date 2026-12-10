//! `kapel start` leaves a core that outlives the command and belongs to no client (R-010).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

/// A guard against a hang, not a speed limit: a loaded machine can take long.
const LIMIT: Duration = Duration::from_secs(120);

/// The temp folder and the cores started in it; both go away also after a failed assert.
struct Guard {
    dir: PathBuf,
    cores: Vec<u32>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        for pid in &self.cores {
            let mut kill = Command::new(if cfg!(windows) { "taskkill" } else { "kill" });
            if cfg!(windows) {
                kill.args(["/F", "/PID"]);
            }
            drop(kill.arg(pid.to_string()).status());
        }
        drop(std::fs::remove_dir_all(&self.dir));
    }
}

impl Guard {
    /// A guard of an empty temp folder.
    fn new(name: &str) -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("{name}{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir)?;
        Ok(Guard { dir, cores: Vec::new() })
    }

    /// Notes the core that this output of `kapel start` names.
    fn note(&mut self, text: &str) {
        let pid = text.trim().strip_prefix("kapel core started, pid ");
        self.cores.extend(pid.and_then(|p| p.parse::<u32>().ok()));
    }

    /// The last 40 lines of every `core.log` under the folder, to name what a silent core was doing.
    fn logs(&self) -> String {
        let (mut found, mut todo) = (String::new(), vec![self.dir.clone()]);
        while let Some(dir) = todo.pop() {
            let entries = std::fs::read_dir(&dir).into_iter().flatten().flatten();
            for path in entries.map(|e| e.path()) {
                if path.is_dir() {
                    todo.push(path);
                } else if path.file_name().is_some_and(|n| n == "core.log") {
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    let lines: Vec<&str> = text.lines().collect();
                    let tail = lines[lines.len().saturating_sub(40)..].join("\n");
                    found.push_str(&format!("\n--- {} ---\n{tail}", path.display()));
                }
            }
        }
        found
    }

    /// Runs `kapel` with its output in a file (a pipe could be held open by the core); notes a started core.
    fn run(&mut self, args: &[&str], paths: &[(&str, &Path)]) -> std::io::Result<(Option<i32>, String)> {
        let file = self.dir.join("out.txt");
        let out = File::create(&file)?;
        let mut command = Command::new(env!("CARGO_BIN_EXE_kapel"));
        command.args(args);
        for (flag, path) in paths {
            command.arg(flag).arg(path);
        }
        let status = command.stdout(out.try_clone()?).stderr(out).status()?;
        let text = std::fs::read_to_string(file)?;
        self.note(&text);
        Ok((status.code(), text))
    }
}

#[test]
fn start_leaves_a_core_of_its_own() -> Result<(), Box<dyn std::error::Error>> {
    let mut guard = Guard::new("kd-")?;
    let (journal, socket) = (guard.dir.join("j/j.jsonl"), guard.dir.join("r/s"));
    let paths = [("--journal", journal.as_path()), ("--socket", socket.as_path())];

    let (code, text) = guard.run(&["start"], &paths)?;
    assert_eq!((code, guard.cores.len()), (Some(0), 1), "{text}");
    for _ in 0..2 {
        let (code, text) = guard.run(&["status"], &paths[1..])?;
        assert_eq!(code, Some(0), "{text}{}", guard.logs());
    }
    let second = guard.run(&["start"], &paths)?;
    assert_eq!(second, (Some(0), "kapel core is already running\n".to_string()));
    #[cfg(target_os = "linux")]
    {
        // The group is the third field after the command name in brackets.
        let group = |who: String| -> std::io::Result<Option<String>> {
            let stat = std::fs::read_to_string(format!("/proc/{who}/stat"))?;
            let fields = stat.rsplit_once(')').map(|(_, rest)| rest);
            Ok(fields.and_then(|f| f.split_whitespace().nth(2)).map(String::from))
        };
        let (core, own) = (group(guard.cores[0].to_string())?, group("self".to_string())?);
        assert!(core.is_some() && own.is_some() && core != own, "{core:?} {own:?}");
    }

    let (folder, other) = (guard.dir.join("d"), guard.dir.join("b"));
    std::fs::create_dir_all(&folder)?;
    let broken = [("--journal", folder.as_path()), ("--socket", other.as_path())];
    let (code, text) = guard.run(&["start"], &broken)?;
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("core.log"), "{text}");

    let stopped = guard.run(&["stop"], &paths[1..])?;
    assert_eq!(
        stopped,
        (Some(0), "kapel core stopped\n".to_string()),
        "{}",
        guard.logs()
    );
    // The process is gone or going: its pid may be reused, so the guard must not kill it any more.
    guard.cores.clear();
    let gone = (Some(3), "kapel core is not running\n".to_string());
    assert_eq!(guard.run(&["status"], &paths[1..])?, gone);
    assert_eq!(guard.run(&["stop"], &paths[1..])?, gone);
    let events = std::fs::read_to_string(&journal)?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<Vec<serde_json::Value>, _>>()?;
    let command = events
        .iter()
        .position(|e| e["kind"] == "owner_command" && e["data"]["command"] == "stop");
    let end = events.iter().rposition(|e| e["kind"] == "core_stopped");
    assert!(command.is_some() && end > command, "{events:?}");
    Ok(())
}

#[test]
fn start_through_pipes_returns_while_the_core_runs() -> Result<(), Box<dyn std::error::Error>> {
    let mut guard = Guard::new("kd pipe ")?;
    let (journal, socket) = (guard.dir.join("j j/j.jsonl"), guard.dir.join("r r/s"));
    let mut start = Command::new(env!("CARGO_BIN_EXE_kapel"));
    start.arg("start").arg("--journal").arg(&journal);
    start.arg("--socket").arg(&socket);
    let (send, receive) = mpsc::channel();
    // `output` reads both pipes to their end, which never comes while the core holds one.
    std::thread::spawn(move || send.send(start.output()));
    let paths = [("--socket", socket.as_path())];
    let Ok(output) = receive.recv_timeout(LIMIT) else {
        let stopped = guard.run(&["stop"], &paths)?;
        return Err(format!("`kapel start` did not return through pipes; stop: {stopped:?}").into());
    };
    let output = output?;
    let text = String::from_utf8(output.stdout)?;
    guard.note(&text);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        (output.status.code(), guard.cores.len()),
        (Some(0), 1),
        "{text}{errors}"
    );
    let stopped = guard.run(&["stop"], &paths)?;
    assert_eq!(
        stopped,
        (Some(0), "kapel core stopped\n".to_string()),
        "{}",
        guard.logs()
    );
    guard.cores.clear();
    Ok(())
}
