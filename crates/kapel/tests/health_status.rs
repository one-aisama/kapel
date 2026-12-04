//! `kapel status` against a real core: a journal write failure is the top line, a healthy core shows none (R-103).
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

/// Serves a core whose journal may grow by `limit` blocks of 512 bytes past the first start: writes then fail.
fn serve(journal: &Path, socket: &Path, limit: &str) -> std::io::Result<Served> {
    // The first start is journaled before the limit applies, which counts past its records.
    let mut core = kapel_core::core::Core::open(journal).map_err(std::io::Error::other)?;
    kapel::firststart::prepare(&mut core).map_err(std::io::Error::other)?;
    drop(core);
    let limit = match limit.parse::<u64>() {
        Ok(room) => (std::fs::metadata(journal)?.len() / 512 + room).to_string(),
        Err(_) => limit.to_string(),
    };
    let script = "trap '' XFSZ; ulimit -f \"$1\"; exec \"$2\" serve --journal \"$3\" --socket \"$4\"";
    let child = Command::new("sh")
        .args(["-c", script, "sh", &limit, env!("CARGO_BIN_EXE_kapel")])
        .args([journal, socket])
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

/// One command to the core; returns the reply line.
fn command(socket: &Path) -> std::io::Result<String> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(LIMIT))?;
    writeln!(stream, "{{\"type\":\"hello\",\"version\":1}}")?;
    writeln!(stream, "{{\"type\":\"command\",\"command\":\"note\",\"args\":{{}}}}")?;
    let mut reader = BufReader::new(stream);
    let (mut hello, mut line) = (String::new(), String::new());
    reader.read_line(&mut hello)?;
    reader.read_line(&mut line)?;
    Ok(line)
}

fn status(socket: &Path) -> std::io::Result<(Option<i32>, String)> {
    let out = Command::new(env!("CARGO_BIN_EXE_kapel"))
        .args(["status", "--socket"])
        .arg(socket)
        .output()?;
    Ok((out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned()))
}

#[test]
fn a_journal_write_failure_is_the_top_line_of_status() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("kapel-health-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let healthy = serve(&dir.join("j.jsonl"), &dir.join("h.sock"), "unlimited")?;
    command(&dir.join("h.sock"))?;
    let (code, text) = status(&dir.join("h.sock"))?;
    assert_eq!(code, Some(0));
    assert!(!text.contains("journal write failure"), "{text}");
    drop(healthy);

    let failing = serve(&dir.join("f.jsonl"), &dir.join("f.sock"), "2")?;
    for _ in 0..5 {
        command(&dir.join("f.sock"))?;
    }
    let (code, text) = status(&dir.join("f.sock"))?;
    drop(failing);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(code, Some(0));
    assert!(text.starts_with("journal write failure: "), "{text}");
    Ok(())
}
