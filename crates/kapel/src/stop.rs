//! `kapel stop`: asks the running core to stop and waits until it is gone (R-116, R-010).

use kapel_core::channel::{connect, is_socket};
use kapel_core::protocol::Response;
use kapel_core::server::request;
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::time::{Duration, Instant};

/// Longest wait for the reply, and then for the core to be gone: a running turn of the build loop is finished first.
const WAIT: Duration = Duration::from_secs(30);

/// Stops the core on `socket`; exit code 3 when nothing can be connected to, 1 when the core answers with an error or
/// confirms the stop and does not go away, 4 when it is still there and gives neither a confirmation nor an error within
/// the wait or before it closes.
pub fn stop(socket: &Path, out: &mut impl Write) -> i32 {
    stop_within(socket, out, WAIT)
}

fn stop_within(socket: &Path, out: &mut impl Write, wait: Duration) -> i32 {
    // `request` does not tell a failed connect from a failed reply, so the connect is tried on its own first.
    if connect(socket).is_err() {
        drop(writeln!(out, "kapel core is not running"));
        return 3;
    }
    let gone = || is_socket(socket).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    let command = "{\"type\":\"command\",\"command\":\"stop\",\"args\":{}}";
    let reply = request(socket, command, wait).map(|lines| {
        lines.iter().find_map(|l| match serde_json::from_str(l) {
            Ok(Response::Ack { .. }) => Some(Ok(())),
            Ok(Response::Error { message, .. }) => Some(Err(message)),
            _ => None,
        })
    });
    match reply {
        Ok(Some(Ok(()))) => {}
        Ok(Some(Err(message))) => {
            eprintln!("kapel stop: {message}");
            return 1;
        }
        // The core went away between the connect and the reply.
        _ if gone() => {
            drop(writeln!(out, "kapel core stopped"));
            return 0;
        }
        failed => {
            let why = failed.map_or_else(|e| e.to_string(), |_| "the connection closed without a reply".into());
            eprintln!("kapel stop: the core did not answer: {why}");
            drop(writeln!(out, "kapel core is busy"));
            return 4;
        }
    }
    // The core removes its socket only after it has recorded `core_stopped`.
    let deadline = Instant::now() + wait;
    while !gone() {
        if Instant::now() >= deadline {
            eprintln!("kapel stop: the core confirmed the stop but is still there");
            return 1;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(writeln!(out, "kapel core stopped"));
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::channel::{UnixListener, UnixStream, owner_only, remove};
    use std::io::{self, Read};
    use std::path::PathBuf;

    const SHORT: Duration = Duration::from_millis(200);

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> io::Result<Self> {
            let dir = std::env::temp_dir().join(format!("kapel-stop-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    /// Longest the stand-in waits for a connection or for the end of one; also the stop's wait where it must not expire.
    const PATIENCE: Duration = Duration::from_secs(30);

    /// What the stand-in does with a connection it has read to its end.
    #[derive(Clone, Copy)]
    enum Then {
        /// Writes the text and closes.
        Reply(&'static str),
        /// Keeps the connection open, without an answer, until the stop has returned.
        Hold,
        /// On the command connection removes the socket file; closes without an answer.
        RemoveAndClose,
    }

    /// The next connection of a non-blocking `listener`; an error when none comes in time.
    fn accept(listener: &UnixListener) -> io::Result<UnixStream> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            match listener.accept() {
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                accepted => {
                    let (stream, _) = accepted?;
                    // On Windows the accepted socket inherits the listener's non-blocking mode.
                    stream.set_nonblocking(false)?;
                    stream.set_read_timeout(Some(PATIENCE))?;
                    return Ok(stream);
                }
            }
        }
    }

    /// Runs the stop against a stand-in that reads each connection to its end and then does `then`; the socket file stays
    /// unless `then` removes it. `wait` is the stop's wait: `SHORT` only where it is to expire. Returns the exit code and
    /// stdout.
    fn against(name: &str, then: Then, wait: Duration) -> io::Result<(i32, String)> {
        let dir = Dir::new(name)?;
        let socket = dir.0.join("s.sock");
        let listener = UnixListener::bind(&socket)?;
        owner_only(&socket)?;
        listener.set_nonblocking(true)?;
        let path = socket.clone();
        let stand_in = std::thread::spawn(move || -> io::Result<Vec<UnixStream>> {
            let mut held = Vec::new();
            // The first connection is the probe, the second one carries the command.
            for connection in 0..2 {
                let mut stream = accept(&listener)?;
                stream.read_to_end(&mut Vec::new())?;
                match then {
                    // The probe is already closed, so a write to it may fail.
                    Then::Reply(reply) => drop(stream.write_all(reply.as_bytes())),
                    Then::Hold => held.push(stream),
                    Then::RemoveAndClose if connection == 1 => remove(&path)?,
                    Then::RemoveAndClose => {}
                }
            }
            // The held connections stay open in the result until the thread is joined.
            Ok(held)
        });
        let mut out = Vec::new();
        let code = stop_within(&socket, &mut out, wait);
        stand_in
            .join()
            .map_err(|_| io::Error::other("the stand-in panicked"))??;
        Ok((code, String::from_utf8_lossy(&out).into_owned()))
    }

    #[test]
    fn no_listener_is_not_running() -> io::Result<()> {
        let dir = Dir::new("none")?;
        let socket = dir.0.join("s.sock");
        let mut out = Vec::new();
        assert_eq!(stop_within(&socket, &mut out, SHORT), 3);
        assert_eq!(out, b"kapel core is not running\n");
        Ok(())
    }

    #[test]
    fn a_close_without_an_answer_is_busy() -> io::Result<()> {
        let busy = (4, "kapel core is busy\n".to_owned());
        assert_eq!(against("silent", Then::Reply(""), PATIENCE)?, busy);
        let hello = "{\"type\":\"hello\",\"version\":1,\"core\":\"0.1.0\"}\n";
        assert_eq!(against("hello", Then::Reply(hello), PATIENCE)?, busy);
        Ok(())
    }

    #[test]
    fn no_answer_within_the_wait_is_busy() -> io::Result<()> {
        let started = Instant::now();
        let busy = (4, "kapel core is busy\n".to_owned());
        assert_eq!(against("hold", Then::Hold, SHORT)?, busy);
        assert!(started.elapsed() >= SHORT && started.elapsed() < PATIENCE);
        Ok(())
    }

    #[test]
    fn a_core_gone_without_a_reply_is_stopped() -> io::Result<()> {
        let stopped = (0, "kapel core stopped\n".to_owned());
        assert_eq!(against("gone", Then::RemoveAndClose, PATIENCE)?, stopped);
        Ok(())
    }

    #[test]
    fn an_error_reply_fails_with_nothing_on_stdout() -> io::Result<()> {
        let reply = "{\"type\":\"error\",\"code\":\"not_ready\",\"message\":\"no\"}\n";
        assert!(matches!(serde_json::from_str(reply), Ok(Response::Error { .. })));
        assert_eq!(against("error", Then::Reply(reply), PATIENCE)?, (1, String::new()));
        Ok(())
    }

    #[test]
    fn an_ack_with_the_socket_left_fails_after_the_wait() -> io::Result<()> {
        let reply = "{\"type\":\"ack\",\"seq\":1}\n";
        assert!(matches!(serde_json::from_str(reply), Ok(Response::Ack { .. })));
        let started = Instant::now();
        assert_eq!(against("ack", Then::Reply(reply), SHORT)?, (1, String::new()));
        assert!(started.elapsed() >= SHORT && started.elapsed() < WAIT);
        Ok(())
    }
}
