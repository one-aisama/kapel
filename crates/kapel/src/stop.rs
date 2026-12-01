//! `kapel stop`: asks the running core to stop and waits until it is gone (R-116, R-010).

use kapel_core::channel::is_socket;
use kapel_core::protocol::Response;
use kapel_core::server::request;
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::time::{Duration, Instant};

/// Longest wait for the reply, and then for the core to be gone: a running turn of the build loop is finished first.
const WAIT: Duration = Duration::from_secs(30);

/// Stops the core on `socket`; exit code 3 when no core answers, 1 when it does not confirm or does not go away.
pub fn stop(socket: &Path, out: &mut impl Write) -> i32 {
    let command = "{\"type\":\"command\",\"command\":\"stop\",\"args\":{}}";
    let lines = request(socket, command, WAIT).unwrap_or_default();
    if lines.is_empty() {
        drop(writeln!(out, "kapel core is not running"));
        return 3;
    }
    let reply = lines.iter().find_map(|l| match serde_json::from_str(l) {
        Ok(Response::Ack { .. }) => Some(Ok(())),
        Ok(Response::Error { message, .. }) => Some(Err(message)),
        _ => None,
    });
    if let Err(message) = reply.unwrap_or_else(|| Err("the core did not confirm the stop".into())) {
        eprintln!("kapel stop: {message}");
        return 1;
    }
    // The core removes its socket only after it has recorded `core_stopped`.
    let deadline = Instant::now() + WAIT;
    while !is_socket(socket).is_err_and(|e| e.kind() == ErrorKind::NotFound) {
        if Instant::now() >= deadline {
            eprintln!("kapel stop: the core confirmed the stop but is still there");
            return 1;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(writeln!(out, "kapel core stopped"));
    0
}
