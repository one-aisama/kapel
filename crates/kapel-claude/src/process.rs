//! Run a Claude Code process: lines in, parsed output events on a channel.

use crate::incoming::{Incoming, ParseError, parse_line};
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

/// A running child with a line-based two-way stream; killed when dropped.
pub struct Process {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<Event>,
}

impl Process {
    /// Start `program args…` (a local `claude` or an `ssh user@host /path/to/run.sh` command).
    pub fn spawn(program: &str, args: &[String]) -> Result<Self, ProcessError> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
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

    /// Kill the child and wait for it.
    pub async fn kill(&mut self) -> Result<(), ProcessError> {
        Ok(self.child.kill().await?)
    }

    /// Kill the child and wait for it.
    pub async fn close(mut self) -> Result<(), ProcessError> {
        self.kill().await
    }
}
