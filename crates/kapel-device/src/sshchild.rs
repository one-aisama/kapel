//! A child process run with a time limit (R-061, R-064).

use std::fmt;
use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// How often the child is polled.
const POLL: Duration = Duration::from_millis(10);
/// How long the pipes may stay open after the child has ended.
const PIPE_WAIT: Duration = Duration::from_secs(5);

/// Why a run gave no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshRunError {
    /// The ssh program could not be started.
    Start(String),
    /// The time limit passed, or a pipe stayed open after the end of ssh.
    TimedOut,
    /// ssh itself failed or was ended by a signal.
    Unreachable(String),
}

impl fmt::Display for SshRunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start(why) => write!(f, "ssh did not start: {why}"),
            Self::TimedOut => f.write_str("the ssh run timed out"),
            Self::Unreachable(why) => write!(f, "the device is unreachable: {why}"),
        }
    }
}

impl std::error::Error for SshRunError {}

/// Reads a whole pipe on its own thread.
fn drain(pipe: Option<impl Read + Send + 'static>) -> Receiver<io::Result<Vec<u8>>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = match pipe {
            Some(mut pipe) => pipe.read_to_end(&mut bytes).map(|_| bytes),
            None => Ok(bytes),
        };
        // Nobody listens any more after a time out.
        let _ = sender.send(read);
    });
    receiver
}

/// What a reader thread read, waiting for it at most `wait`.
fn collect(pipe: &Receiver<io::Result<Vec<u8>>>, wait: Duration) -> Result<Vec<u8>, SshRunError> {
    pipe.recv_timeout(wait)
        .map_err(|_| SshRunError::TimedOut)?
        .map_err(|error| SshRunError::Unreachable(error.to_string()))
}

/// The end of the child; at the limit it is killed and waited for.
fn wait_within(child: &mut Child, limit: Duration) -> Result<ExitStatus, SshRunError> {
    let started = Instant::now();
    let failure = loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if started.elapsed() >= limit => break SshRunError::TimedOut,
            Ok(None) => thread::sleep(POLL),
            Err(error) => break SshRunError::Unreachable(error.to_string()),
        }
    };
    // The kill fails only if the child has already ended; the wait reaps it.
    let _ = child.kill();
    let _ = child.wait();
    Err(failure)
}

/// A watcher that kills `child` once this process is gone (R-072): only this process holds the other end of its
/// stdin, so the read ends with it. Its own process group keeps it alive when the core's group is stopped.
#[cfg(unix)]
fn watch(child: &Child) -> io::Result<Child> {
    use std::os::unix::process::CommandExt;
    Command::new("sh")
        .args(["-c", "read -r _; kill -9 \"$1\"", "sh", &child.id().to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
}

/// Runs `command` with `input` on its stdin for at most `limit`; gives the status, stdout and stderr.
pub fn run_bounded(
    mut command: Command,
    input: &[u8],
    limit: Duration,
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), SshRunError> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| SshRunError::Start(error.to_string()))?;
    if let Some(mut stdin) = child.stdin.take() {
        let input = input.to_vec();
        // A command may end without reading all of its input: its exit status tells the outcome.
        thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    // Without a watcher the time limit still holds.
    #[cfg(unix)]
    let watcher = watch(&child);
    let status = wait_within(&mut child, limit);
    #[cfg(unix)]
    if let Ok(mut watcher) = watcher {
        // Killed before `wait` closes its stdin, so it never signals the id of a reaped child.
        let _ = watcher.kill();
        let _ = watcher.wait();
    }
    let status = status?;
    let ended = Instant::now();
    let stdout = collect(&stdout, PIPE_WAIT)?;
    let stderr = collect(&stderr, PIPE_WAIT.saturating_sub(ended.elapsed()))?;
    Ok((status, stdout, stderr))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_missing_program_is_start() {
        let command = Command::new("kapel-no-such-program");
        let result = run_bounded(command, b"", Duration::from_secs(10));
        assert!(matches!(result, Err(SshRunError::Start(_))), "{result:?}");
    }

    #[test]
    fn input_and_a_few_hundred_kib_go_both_ways() {
        let input = vec![b'x'; 300 * 1024];
        let command = sh("tee /dev/stderr; exit 3");
        let result = run_bounded(command, &input, Duration::from_secs(30));
        let (status, stdout, stderr) = result.unwrap();
        assert_eq!(status.code(), Some(3));
        assert!(stdout == input, "{} bytes", stdout.len());
        assert!(stderr == input, "{} bytes", stderr.len());
    }

    #[test]
    fn a_sleeping_command_times_out_quickly() {
        let started = Instant::now();
        let result = run_bounded(sh("exec sleep 30"), b"", Duration::from_millis(200));
        assert_eq!(result, Err(SshRunError::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
