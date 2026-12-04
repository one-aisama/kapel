//! The serving loop retries a failed journal and keeps one failure signal in it after it healed (R-103).
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The upper limit of every wait and timeout here, generous for a loaded machine; a wait ends on its event.
const LIMIT: Duration = Duration::from_secs(120);

/// A served core that is killed when the test ends, also after a failed assert.
struct Served(Child);

impl Drop for Served {
    fn drop(&mut self) {
        drop(self.0.kill());
        drop(self.0.wait());
    }
}

/// Serves a core whose journal may grow by under 2 blocks of 512 bytes past the first start: writes then fail.
fn serve(journal: &Path, socket: &Path) -> std::io::Result<Served> {
    // The first start is journaled before the limit applies, which counts past its records.
    let mut core = kapel_core::core::Core::open(journal).map_err(std::io::Error::other)?;
    kapel::firststart::prepare(&mut core).map_err(std::io::Error::other)?;
    drop(core);
    let blocks = std::fs::metadata(journal)?.len() / 512 + 2;
    let script = "trap '' XFSZ; ulimit -f \"$4\"; exec \"$1\" serve --journal \"$2\" --socket \"$3\"";
    let child = Command::new("sh")
        .args(["-c", script, "sh", env!("CARGO_BIN_EXE_kapel")])
        .args([journal, socket])
        .arg(blocks.to_string())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let served = Served(child);
    let end = Instant::now() + LIMIT;
    while Instant::now() < end {
        if UnixStream::connect(socket).is_ok() {
            return Ok(served);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(std::io::Error::other("the core did not start"))
}

/// Sends the lines after hello and returns the reply to the last one.
fn ask(socket: &Path, request: &str) -> std::io::Result<String> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(LIMIT))?;
    writeln!(stream, "{{\"type\":\"hello\",\"version\":1}}")?;
    writeln!(stream, "{request}")?;
    let mut reader = BufReader::new(stream);
    let (mut hello, mut line) = (String::new(), String::new());
    reader.read_line(&mut hello)?;
    reader.read_line(&mut line)?;
    Ok(line)
}

/// The journal fault text in the state reply, if any.
fn fault(socket: &Path) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let reply: serde_json::Value = serde_json::from_str(&ask(socket, "{\"type\":\"state\"}")?)?;
    Ok(reply["journal_fault"].as_str().map(str::to_string))
}

#[test]
fn a_failed_journal_is_retried_and_leaves_one_failure_signal() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("kapel-health-retry-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("h.sock"));
    let _served = serve(&journal, &socket)?;
    for _ in 0..8 {
        ask(&socket, "{\"type\":\"command\",\"command\":\"note\",\"args\":{}}")?;
    }
    let message = fault(&socket)?.ok_or("the journal write did not fail")?;
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(
        fault(&socket)?,
        Some(message.clone()),
        "a failed retry must keep the fault"
    );
    std::fs::write(&journal, "")?;
    let deadline = Instant::now() + LIMIT;
    while fault(&socket)?.is_some() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!(fault(&socket)?, None, "the fault stayed");
    std::thread::sleep(Duration::from_millis(2500));
    let text = std::fs::read_to_string(&journal)?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        text.matches("\"kind\":\"journal_recovered\",\"prev").count(),
        1,
        "{text}"
    );
    assert_eq!(
        text.matches("\"kind\":\"journal_write_failure\",\"prev").count(),
        1,
        "{text}"
    );
    let quoted = serde_json::to_string(&message)?;
    assert!(text.contains(&format!("\"message\":{quoted}")), "{text}");
    Ok(())
}
