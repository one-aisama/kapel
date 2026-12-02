//! The real `kapel serve` scrubs secret values from its journal (R-102).
#![cfg(unix)]

use kapel_core::server::request;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(20);

/// The served core and its temp folder; both go away also after a failed assert.
struct Served(Child, PathBuf);

impl Drop for Served {
    fn drop(&mut self) {
        drop(self.0.kill());
        drop(self.0.wait());
        drop(std::fs::remove_dir_all(&self.1));
    }
}

#[test]
fn secret_values_never_reach_the_journal() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("kapel-secrets-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(dir.join("kapel"))?;
    std::fs::write(dir.join("kapel/config.toml"), "secret_env = [\"LISTED_ONE\"]")?;
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let (auto, listed) = ("auto-value-1234567", "Zq9");
    let child = Command::new(env!("CARGO_BIN_EXE_kapel"))
        .arg("serve")
        .arg("--journal")
        .arg(&journal)
        .arg("--socket")
        .arg(&socket)
        .env("HOME", &dir)
        .env("XDG_CONFIG_HOME", &dir)
        .env("MY_API_TOKEN", auto)
        .env("LISTED_ONE", listed)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let served = Served(child, dir.clone());
    let line = serde_json::json!({"type": "command", "command": "pause", "args": {"a": auto, "b": listed}});
    let started = Instant::now();
    let sent = loop {
        match request(&socket, &line.to_string(), WAIT) {
            Ok(lines) => break lines,
            Err(e) if started.elapsed() > WAIT => return Err(e.into()),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    assert!(sent.iter().any(|l| l.contains("\"ack\"")), "{sent:?}");
    let stop = Command::new(env!("CARGO_BIN_EXE_kapel"))
        .arg("stop")
        .arg("--socket")
        .arg(&socket)
        .status()?;
    assert!(stop.success());
    let mut served = served;
    let deadline = Instant::now() + WAIT;
    while served.0.try_wait()?.is_none() {
        assert!(Instant::now() < deadline, "the core did not stop");
        std::thread::sleep(Duration::from_millis(20));
    }
    let text = std::fs::read_to_string(&journal)?;
    assert!(
        !text.contains(auto) && !text.contains(listed),
        "a secret value is in the journal"
    );
    assert!(text.contains("secret:MY_API_TOKEN") && text.contains("secret:LISTED_ONE"));
    Ok(())
}
