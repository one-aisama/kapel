//! Unix socket server of the core and a sync client helper; the Windows named pipe is a later unit.

use crate::codec::encode_line;
use crate::core::Core;
use crate::failures::core_stopped_cleanly;
use crate::handler::{Session, pending_events, respond_line};
use crate::protocol::PROTOCOL_VERSION;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often a client loop and the accept loop look at the stop flag.
const POLL: Duration = Duration::from_millis(20);
/// Longest wait for a client to take a write.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

fn busy(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

fn timed_out(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
}

/// Serves one client until it disconnects or `stop` is set: answers, then the events it subscribed to.
fn serve_client(core: &Mutex<Core>, stream: UnixStream, stop: &AtomicBool) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(POLL))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut out = stream;
    let (mut session, mut line) = (Session::default(), Vec::new());
    while !stop.load(Ordering::Relaxed) {
        let complete = match reader.read_until(b'\n', &mut line) {
            Ok(0) => return Ok(()),
            Ok(_) => line.ends_with(b"\n"),
            Err(e) if timed_out(&e) => false,
            Err(e) => return Err(e),
        };
        let mut lines = Vec::new();
        {
            let mut core = core.lock().map_err(busy)?;
            if complete {
                let text = std::str::from_utf8(&line).unwrap_or("invalid utf-8\n");
                lines = respond_line(&mut core, &mut session, text);
                line.clear();
            }
            lines.extend(
                pending_events(&core, &mut session)
                    .iter()
                    .filter_map(|r| encode_line(r).ok()),
            );
        }
        for l in lines {
            out.write_all(l.as_bytes())?;
        }
    }
    Ok(())
}

/// Serves the core on a Unix socket until `stop` is set, then records `core_stopped` and removes the socket.
pub fn serve(core: Core, socket: &Path, stop: Arc<AtomicBool>) -> io::Result<()> {
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let (core, stop) = (Mutex::new(core), &*stop);
    let mut result = Ok(());
    std::thread::scope(|scope| {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let core = &core;
                    scope.spawn(move || drop(serve_client(core, stream, stop)));
                }
                Err(e) if timed_out(&e) => std::thread::sleep(POLL),
                Err(e) => {
                    result = Err(e);
                    stop.store(true, Ordering::Relaxed);
                }
            }
        }
    });
    let stopped = core
        .into_inner()
        .map_err(busy)
        .and_then(|mut c| c.record(core_stopped_cleanly()).map(drop).map_err(busy));
    drop(std::fs::remove_file(socket));
    result.and(stopped)
}

/// Sends `hello` and then `line` to the core on `socket`; returns every reply line until the core closes.
pub fn request(socket: &Path, line: &str, timeout: Duration) -> io::Result<Vec<String>> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    writeln!(stream, "{{\"type\":\"hello\",\"version\":{PROTOCOL_VERSION}}}\n{line}")?;
    stream.shutdown(std::net::Shutdown::Write)?;
    BufReader::new(stream).lines().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::TmpDir;

    type R = Result<(), Box<dyn std::error::Error>>;
    const WAIT: Duration = Duration::from_secs(3);

    #[test]
    fn answers_hello_and_state_then_stop_removes_the_socket() -> R {
        let dir = TmpDir::new("server", "state")?;
        let mut core = Core::open_quiet(&dir.join("j.jsonl"))?;
        let unit = serde_json::json!({"seq": 1, "kind": "status", "project": "kapel", "who": {"role": "program"},
            "unit": "U-1", "data": {"status": "running"}});
        core.append(serde_json::from_value(unit)?)?;
        let (socket, stop) = (dir.join("s.sock"), Arc::new(AtomicBool::new(false)));
        let (s, t) = (socket.clone(), stop.clone());
        let handle = std::thread::spawn(move || serve(core, &s, t));
        let started = std::time::Instant::now();
        while !socket.exists() && started.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(10));
        }
        let lines = request(&socket, "{\"type\":\"state\"}", WAIT)?;
        assert!(lines[0].contains("\"hello\"") && lines[1].contains("U-1"), "{lines:?}");
        assert_eq!(std::fs::metadata(&socket)?.permissions().mode() & 0o777, 0o600);
        stop.store(true, Ordering::Relaxed);
        let started = std::time::Instant::now();
        while !handle.is_finished() && started.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(handle.is_finished(), "stop did not end the server");
        handle.join().map_err(|_| "server panicked")??;
        assert!(!socket.exists());
        Ok(())
    }
}
