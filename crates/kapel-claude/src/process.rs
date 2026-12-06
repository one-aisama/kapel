//! Run a Claude Code process: lines in, parsed output events on a channel.

use crate::incoming::{Incoming, ParseError, parse_line};
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;

#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    #[error("process I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("process stdin/stdout is not piped")]
    NoPipe,
}

/// One thing the child produced; a read error is not the same as the end of output.
#[derive(Debug)]
pub enum Event {
    /// A parsed (or unparsable) stdout line.
    Line(Result<Incoming, ParseError>),
    /// A line from the child's stderr (for the log).
    Stderr(String),
    /// Reading stdout failed (e.g. not UTF-8); nothing follows from stdout.
    ReadError(std::io::Error),
}

/// A running child with a line-based two-way stream; killed when dropped (on unix with its whole process group).
pub struct Process {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<Event>,
}

/// Start the command; on unix wait out "text file busy" (R-133), as another thread may still hold the program file open for writing.
#[cfg(unix)]
fn spawn_command(command: &mut Command) -> std::io::Result<Child> {
    const TEXT_FILE_BUSY: i32 = 26;
    let mut tries = 1;
    loop {
        match command.spawn() {
            Err(e) if e.raw_os_error() == Some(TEXT_FILE_BUSY) && tries < 40 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

#[cfg(not(unix))]
fn spawn_command(command: &mut Command) -> std::io::Result<Child> {
    command.spawn()
}

impl Process {
    /// Start `program args…` (a local `claude` or an `ssh user@host /path/to/run.sh` command).
    pub fn spawn(program: &str, args: &[String]) -> Result<Self, ProcessError> {
        Self::spawn_in(program, args, None)
    }

    /// Like `spawn`, with `cwd` as the child's working folder when given.
    pub fn spawn_in(program: &str, args: &[String], cwd: Option<&Path>) -> Result<Self, ProcessError> {
        let mut command = Command::new(program);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        // A group of its own, so that the helpers the child starts can be ended with it (R-101).
        #[cfg(unix)]
        command.process_group(0);
        command
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = spawn_command(&mut command)?;
        let stdin = child.stdin.take().ok_or(ProcessError::NoPipe)?;
        let stdout = child.stdout.take().ok_or(ProcessError::NoPipe)?;
        let stderr = child.stderr.take().ok_or(ProcessError::NoPipe)?;
        let (tx, lines) = mpsc::channel(64);
        let err_tx = tx.clone();
        tokio::spawn(async move {
            // Bytes up to the newline, decoded lossily: a bad byte must not end the stderr log.
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let text = String::from_utf8_lossy(&buf);
                        let line = text.trim_end_matches(['\n', '\r']).to_string();
                        if err_tx.send(Event::Stderr(line)).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout).lines();
            loop {
                match reader.next_line().await {
                    Ok(Some(line)) if line.trim().is_empty() => {}
                    Ok(Some(line)) => {
                        if tx.send(Event::Line(parse_line(&line))).await.is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        let _ = tx.send(Event::ReadError(e)).await;
                        break;
                    }
                }
            }
        });
        Ok(Self { child, stdin, lines })
    }

    /// Write one line (as returned by `outgoing`) followed by a newline.
    pub async fn send(&mut self, line: &str) -> Result<(), ProcessError> {
        self.stdin.write_all(line.as_bytes()).await?;
        self.stdin.write_all(b"\n").await?;
        Ok(self.stdin.flush().await?)
    }

    /// Next event; `None` once the process closed its output and stderr.
    /// Stderr lines and stdout events have no defined order between them; each stream keeps its own order.
    pub async fn recv(&mut self) -> Option<Event> {
        self.lines.recv().await
    }

    /// Kill the child (on unix its whole process group) and wait for it.
    pub async fn kill(&mut self) -> Result<(), ProcessError> {
        self.end_group();
        Ok(self.child.kill().await?)
    }

    /// Kill the child (on unix its whole process group, also if the child already exited) and wait for it.
    pub async fn close(mut self) -> Result<(), ProcessError> {
        self.kill().await
    }

    /// SIGKILL to the child's process group, only while the child is not reaped: until then its id cannot be reused.
    #[cfg(unix)]
    fn end_group(&self) {
        use rustix::process::{Pid, Signal, kill_process_group};
        // `id` is `None` once the child was waited for.
        let id = self.child.id().and_then(|id| i32::try_from(id).ok());
        if let Some(group) = id.and_then(Pid::from_raw) {
            // A failure leaves nothing more to do for the group; the child itself is killed by the caller.
            let _ = kill_process_group(group, Signal::KILL);
        }
    }

    #[cfg(not(unix))]
    fn end_group(&self) {}
}

impl Drop for Process {
    fn drop(&mut self) {
        // Runs before `child` is dropped, so the group is signalled before anything can reap the child.
        self.end_group();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use rustix::process::{Pid, test_kill_process};
    use std::time::Duration;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A shell that starts a background sleep, writes the sleep's pid to the file `$0` and waits for it.
    const HELPER: &str = r#"sleep 30 & echo $! > "$0.new" && mv "$0.new" "$0"; wait"#;

    /// Start the shell; returns it with the pid of its background sleep.
    async fn with_helper(name: &str) -> Result<(Process, Pid), Box<dyn std::error::Error>> {
        let file = std::env::temp_dir().join(format!("kapel-claude-group-{}-{name}", std::process::id()));
        let path = file.to_str().ok_or("path is not UTF-8")?;
        let process = Process::spawn("sh", &["-c".into(), HELPER.into(), path.into()])?;
        for _ in 0..100 {
            if let Ok(text) = std::fs::read_to_string(&file) {
                std::fs::remove_file(&file)?;
                let pid = Pid::from_raw(text.trim().parse()?).ok_or("pid is zero")?;
                test_kill_process(pid)?;
                return Ok((process, pid));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Err("no pid file".into())
    }

    #[tokio::test]
    async fn spawn_in_starts_the_child_in_the_given_folder() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-claude-cwd-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let script = r#"printf '{"type":"echo","cwd":"%s"}\n' "$(pwd)""#;
        let mut process = Process::spawn_in("sh", &["-c".into(), script.into()], Some(&dir))?;
        let mut printed = None;
        while let Some(event) = tokio::time::timeout(Duration::from_secs(5), process.recv()).await? {
            if let Event::Line(Ok(Incoming::Other(v))) = event {
                printed = v["cwd"].as_str().map(std::path::PathBuf::from);
                break;
            }
        }
        let printed = printed.ok_or("no cwd line")?;
        assert_eq!(printed.canonicalize()?, dir.canonicalize()?);
        std::fs::remove_dir(&dir)?;
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn spawn_in_waits_while_the_program_file_is_busy() -> R {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("kapel-claude-busy-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let script = dir.join("run.sh");
        std::fs::write(&script, "#!/bin/sh\nprintf '{\"type\":\"busy\"}\\n'\n")?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
        let writer = std::fs::OpenOptions::new().append(true).open(&script)?;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(writer);
        });
        let mut process = Process::spawn_in(script.to_str().ok_or("path is not UTF-8")?, &[], None)?;
        let mut seen = false;
        while let Some(event) = tokio::time::timeout(Duration::from_secs(5), process.recv()).await? {
            if let Event::Line(Ok(Incoming::Other(v))) = event {
                seen = v["type"] == "busy";
                break;
            }
        }
        assert!(seen, "no line from the script");
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    async fn gone_within_5s(pid: Pid) -> bool {
        for _ in 0..100 {
            if test_kill_process(pid).is_err() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    #[tokio::test]
    async fn close_ends_the_helpers_of_the_child() -> R {
        let (process, helper) = with_helper("close").await?;
        process.close().await?;
        assert!(gone_within_5s(helper).await);
        Ok(())
    }

    #[tokio::test]
    async fn drop_ends_the_helpers_of_the_child() -> R {
        let (process, helper) = with_helper("drop").await?;
        drop(process);
        assert!(gone_within_5s(helper).await);
        Ok(())
    }
}
