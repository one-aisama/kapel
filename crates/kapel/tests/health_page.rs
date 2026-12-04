//! The health page over the client link: a healthy core answers no fault, a broken journal write shows it (R-103).
#![cfg(target_os = "linux")]

use kapel_core::client::CoreLink;
use kapel_link::{Action, Health, Link, Page, Query, Reply};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

/// The upper limit of every wait and client timeout here; generous for a loaded machine.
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
    let started = Instant::now();
    while started.elapsed() < LIMIT {
        if UnixStream::connect(socket).is_ok() {
            return Ok(served);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(std::io::Error::other("the core did not start"))
}

/// Serves a core under `limit`, writes to its journal through the link and reads the health page.
fn health_after_writes(dir: &Path, name: &str, limit: &str) -> Result<Page, Box<dyn std::error::Error>> {
    let socket = dir.join(format!("{name}.sock"));
    let _served = serve(&dir.join(format!("{name}.jsonl")), &socket, limit)?;
    let mut link = CoreLink::new(socket, LIMIT);
    let step = Action::AnswerStep {
        project: "p".to_string(),
        step: "stack".to_string(),
        target: "stack".to_string(),
        reply: Reply::Yes {
            text: "yes".to_string(),
        },
    };
    for _ in 0..5 {
        // A refused write is the point of the limited core; the page is what is checked.
        drop(link.act(&step));
    }
    Ok(link.page(&Query::Health).map_err(|e| format!("{e:?}"))?)
}

#[test]
fn the_health_page_carries_the_journal_write_fault() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-health-page-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let healthy = health_after_writes(&dir, "h", "unlimited")?;
    assert_eq!(healthy, Page::Health(Health { journal_fault: None }));
    let failing = health_after_writes(&dir, "f", "2")?;
    assert!(
        matches!(&failing, Page::Health(Health { journal_fault: Some(m) }) if !m.is_empty()),
        "{failing:?}"
    );
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
