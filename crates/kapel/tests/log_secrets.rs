//! The stderr log of the real `kapel` program is scrubbed of secret values like the journal (R-102).
#![cfg(unix)]

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A temp folder; it goes away also after a failed assert.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Runs `command` to its exit and gives its status and stderr.
/// A child not done within 30 s, its stderr included, is killed and is an error.
fn run(command: &mut Command) -> Result<(ExitStatus, Vec<u8>), Box<dyn std::error::Error>> {
    let command = command.stdin(Stdio::null()).stdout(Stdio::null());
    let mut child = command.stderr(Stdio::piped()).spawn()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let pipe = child.stderr.take();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = pipe.map(|mut pipe| pipe.read_to_end(&mut bytes));
        drop(send.send(read.transpose().map(|_| bytes)));
    });
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            let left = deadline.saturating_duration_since(Instant::now());
            return Ok((status, receive.recv_timeout(left)??));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill()?;
    child.wait()?;
    Err("`kapel` did not exit within 30 s".into())
}

#[test]
fn a_secret_value_never_reaches_stderr() -> Result<(), Box<dyn std::error::Error>> {
    let dir = Folder(std::env::temp_dir().join(format!("kapel-log-secrets-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0)?;
    let value = "log-value-1234567";
    let mut command = Command::new(env!("CARGO_BIN_EXE_kapel"));
    command
        .arg("serve")
        .arg("--journal")
        .arg(dir.0.join("j.jsonl"))
        .arg("--socket")
        .arg(dir.0.join("s.sock"))
        .arg("--project")
        .arg(dir.0.join(format!("missing-{value}")))
        .env("HOME", &dir.0)
        .env("XDG_CONFIG_HOME", &dir.0)
        .env("KAPEL_TEST_TOKEN", value);
    let (status, stderr) = run(&mut command)?;
    let log = String::from_utf8_lossy(&stderr);
    assert!(!status.success(), "{log}");
    assert!(log.contains("missing-secret:KAPEL_TEST_TOKEN"), "{log}");
    assert!(!log.contains(value), "{log}");
    Ok(())
}

#[test]
fn the_macro_module_is_the_first_mod_item_of_the_library() {
    let lib = include_str!("../src/lib.rs");
    let first = lib
        .lines()
        .position(|line| line.starts_with("mod ") || line.starts_with("pub mod "));
    let lines: Vec<&str> = lib.lines().collect();
    let found = first.map(|at| (lines[at.saturating_sub(1)], lines[at]));
    assert_eq!(found, Some(("#[macro_use]", "mod logline;")));
}
