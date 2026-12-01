//! Local socket server of the core and a sync client helper, on Linux and Windows.

use crate::channel::{self, UnixListener, UnixStream};
use crate::codec::encode_line;
use crate::core::Core;
use crate::failures::core_stopped_cleanly;
use crate::handler::{Session, pending_events, respond_line};
use crate::protocol::PROTOCOL_VERSION;
use std::io::{self, BufRead, BufReader, Write};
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

/// An accept error of one connection that closed too early, or of an interrupted call: the listener itself still works.
fn transient_accept(e: &io::Error) -> bool {
    use io::ErrorKind::{ConnectionAborted, ConnectionReset, Interrupted};
    matches!(e.kind(), ConnectionAborted | ConnectionReset | Interrupted)
}

/// Serves one admitted client until it disconnects or `stop` is set: answers, then the events it subscribed to.
fn serve_client(core: &Mutex<Core>, mut stream: UnixStream, socket: &Path, stop: &AtomicBool) -> io::Result<()> {
    channel::admit(&mut stream, socket)?;
    // No receive timeout: on Windows a timed-out receive leaves the socket state indeterminate. The reader is a clone of
    // this socket and shares its mode: non-blocking for the reads, blocking for the writes.
    stream.set_nonblocking(true)?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut out = stream;
    let (mut session, mut line) = (Session::default(), Vec::new());
    while !stop.load(Ordering::Relaxed) {
        // A partial line stays in `line` for the next round.
        let (complete, idle) = match reader.read_until(b'\n', &mut line) {
            Ok(0) => return Ok(()),
            Ok(_) => (line.ends_with(b"\n"), false),
            Err(e) if timed_out(&e) => (false, true),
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
        if !lines.is_empty() {
            out.set_nonblocking(false)?;
            for l in lines {
                out.write_all(l.as_bytes())?;
            }
            out.set_nonblocking(true)?;
        }
        if idle {
            std::thread::sleep(POLL);
        }
    }
    Ok(())
}

/// Serves the core on a local socket until `stop` is set, then records `core_stopped` and removes the socket.
/// A stale socket file is replaced; one a live core answers on is `AddrInUse`.
pub fn serve(core: Core, socket: &Path, stop: Arc<AtomicBool>) -> io::Result<()> {
    // Not `Path::exists`: on Windows it can fail for a socket file.
    match channel::is_socket(socket) {
        Ok(false) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "not a socket file")),
        Ok(true) if UnixStream::connect(socket).is_ok() => return Err(io::ErrorKind::AddrInUse.into()),
        Ok(true) => channel::remove(socket)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(socket)?;
    if let Err(e) = channel::owner_only(socket) {
        // The first error is the one to report.
        drop(channel::remove(socket));
        return Err(e);
    }
    listener.set_nonblocking(true)?;
    let (core, stop) = (Mutex::new(core), &*stop);
    let mut result = Ok(());
    std::thread::scope(|scope| {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let core = &core;
                    scope.spawn(move || drop(serve_client(core, stream, socket, stop)));
                }
                Err(e) if timed_out(&e) || transient_accept(&e) => std::thread::sleep(POLL),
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
    drop(channel::remove(socket));
    result.and(stopped)
}

/// Sends `hello` and then `line` to the core on `socket`; returns every reply line until the core closes.
pub fn request(socket: &Path, line: &str, timeout: Duration) -> io::Result<Vec<String>> {
    let mut stream = channel::connect(socket)?;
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
    use std::thread::JoinHandle;
    use std::time::Instant;

    type R = Result<(), Box<dyn std::error::Error>>;
    const STATE: &str = "{\"type\":\"state\"}";
    const WAIT: Duration = Duration::from_secs(3);

    struct Live(TmpDir, std::path::PathBuf, Arc<AtomicBool>, JoinHandle<io::Result<()>>);

    /// Starts a server on a journal that holds unit U-1.
    fn start(name: &str) -> Result<Live, Box<dyn std::error::Error>> {
        let dir = TmpDir::new("server", name)?;
        let mut core = Core::open_quiet(&dir.join("j.jsonl"))?;
        let unit = serde_json::json!({"seq": 1, "kind": "status", "project": "kapel", "who": {"role": "program"},
            "unit": "U-1", "data": {"status": "running"}});
        core.append(serde_json::from_value(unit)?)?;
        let (socket, stop) = (dir.join("s.sock"), Arc::new(AtomicBool::new(false)));
        let (s, t) = (socket.clone(), stop.clone());
        let handle = std::thread::spawn(move || serve(core, &s, t));
        let started = Instant::now();
        while !channel::is_socket(&socket).unwrap_or(false) && started.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(Live(dir, socket, stop, handle))
    }

    fn finish(live: Live) -> R {
        live.2.store(true, Ordering::Relaxed);
        let started = Instant::now();
        while !live.3.is_finished() && started.elapsed() < WAIT {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(live.3.is_finished(), "stop did not end the server");
        live.3.join().map_err(|_| "server panicked")??;
        let left = channel::is_socket(&live.1).map_err(|e| e.kind());
        assert_eq!(left, Err(io::ErrorKind::NotFound));
        drop(live.0);
        Ok(())
    }

    #[test]
    fn only_errors_of_one_connection_or_call_are_transient_for_accept() {
        use io::ErrorKind::{ConnectionAborted, ConnectionReset, Interrupted, Other, PermissionDenied};
        for kind in [ConnectionAborted, ConnectionReset, Interrupted] {
            assert!(transient_accept(&kind.into()), "{kind:?}");
        }
        for kind in [PermissionDenied, Other] {
            assert!(!transient_accept(&kind.into()), "{kind:?}");
        }
    }

    #[test]
    fn answers_hello_and_state_and_stops_cleanly() -> R {
        let live = start("state")?;
        let lines = request(&live.1, STATE, WAIT)?;
        assert!(lines[0].contains("\"hello\"") && lines[1].contains("U-1"), "{lines:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&live.1)?.permissions().mode() & 0o777, 0o600);
        }
        finish(live)
    }

    #[test]
    fn command_is_acked_and_reaches_a_subscriber() -> R {
        let live = start("command")?;
        let mut sub = channel::connect(&live.1)?;
        sub.set_read_timeout(Some(WAIT))?;
        writeln!(sub, "{{\"type\":\"hello\",\"version\":1}}\n{{\"type\":\"subscribe\"}}")?;
        let mut reader = BufReader::new(sub);
        let mut first = String::new();
        reader.read_line(&mut first)?;
        let sent = "{\"type\":\"command\",\"command\":\"pause\",\"args\":{}}";
        assert!(request(&live.1, sent, WAIT)?[1].contains("\"ack\""));
        let mut event = String::new();
        let started = Instant::now();
        while !event.contains("owner_command") {
            event.clear();
            assert!(
                reader.read_line(&mut event)? > 0 && started.elapsed() < WAIT,
                "no event"
            );
        }
        finish(live)
    }

    #[test]
    fn stale_socket_is_replaced_and_live_one_is_kept() -> R {
        let dir = TmpDir::new("server", "stale")?;
        let socket = dir.join("s.sock");
        drop(UnixListener::bind(&socket)?);
        let stop = Arc::new(AtomicBool::new(true));
        serve(Core::open(&dir.join("a.jsonl"))?, &socket, stop.clone())?;
        let live = start("live")?;
        let err = serve(Core::open(&dir.join("b.jsonl"))?, &live.1, stop)
            .err()
            .map(|e| e.kind());
        assert_eq!(err, Some(io::ErrorKind::AddrInUse));
        finish(live)
    }

    #[test]
    fn a_regular_file_is_never_removed() -> R {
        let dir = TmpDir::new("server", "file")?;
        let file = dir.join("j.jsonl");
        std::fs::write(&file, "data")?;
        assert!(
            serve(
                Core::open(&dir.join("a.jsonl"))?,
                &file,
                Arc::new(AtomicBool::new(true))
            )
            .is_err()
        );
        assert_eq!(std::fs::read_to_string(&file)?, "data");
        Ok(())
    }

    #[test]
    fn two_clients_at_once_both_get_answers() -> R {
        let live = start("two")?;
        let a = channel::connect(&live.1)?;
        let other = std::thread::spawn({
            let socket = live.1.clone();
            move || request(&socket, STATE, WAIT)
        });
        assert_eq!(request(&live.1, STATE, WAIT)?.len(), 2);
        assert_eq!(other.join().map_err(|_| "client panicked")??.len(), 2);
        drop(a);
        finish(live)
    }

    #[test]
    fn an_idle_client_stays_connected_and_a_split_line_arrives_whole() -> R {
        let live = start("idle")?;
        let mut client = channel::connect(&live.1)?;
        client.set_read_timeout(Some(WAIT))?;
        std::thread::sleep(Duration::from_millis(500));
        let (head, tail) = STATE.split_at(STATE.len() / 2);
        write!(client, "{{\"type\":\"hello\",\"version\":{PROTOCOL_VERSION}}}\n{head}")?;
        std::thread::sleep(Duration::from_millis(100));
        writeln!(client, "{tail}")?;
        client.shutdown(std::net::Shutdown::Write)?;
        let lines = BufReader::new(client).lines().collect::<io::Result<Vec<_>>>()?;
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("\"hello\"") && lines[1].contains("U-1"), "{lines:?}");
        finish(live)
    }

    #[test]
    fn eight_clients_at_once_all_get_answers() -> R {
        let live = start("eight")?;
        let clients: Vec<_> = (0..8)
            .map(|_| {
                let socket = live.1.clone();
                std::thread::spawn(move || request(&socket, STATE, WAIT))
            })
            .collect();
        for client in clients {
            assert_eq!(client.join().map_err(|_| "client panicked")??.len(), 2);
        }
        finish(live)
    }
}
