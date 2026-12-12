//! `kapel tui` starts a core on its own paths and then reaches it (R-125, R-010).
#![cfg(target_os = "linux")]

use kapel::tuicore::TuiCore;
use kapel_model::testdir::TestDir;
use kapel_tui::nocore::CoreAccess;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The socket of the core, stopped also after a failed assert.
struct Guard(PathBuf);

impl Guard {
    /// Runs `kapel stop` on the socket; true when it stopped a core.
    /// A `kapel stop` still running after 30 s is killed and is an error.
    fn stop(&self) -> Result<bool, Box<dyn std::error::Error>> {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kapel"));
        command.args(["stop", "--socket"]).arg(&self.0);
        let mut child = command.stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait()? {
                return Ok(status.success());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        child.kill()?;
        child.wait()?;
        Err("`kapel stop` did not exit within 30 s".into())
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            eprintln!("{error}");
        }
    }
}

#[test]
fn a_started_core_is_reached_by_connect() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TestDir::new("kt")?;
    let guard = Guard(dir.join("r/s"));
    let mut core = TuiCore {
        program: || Ok(env!("CARGO_BIN_EXE_kapel").into()),
        journal: dir.join("j/j.jsonl"),
        socket: guard.0.clone(),
        busy: false,
        pending: None,
    };
    assert!(core.connect().is_none());
    // A folder where the journal belongs keeps the core from starting.
    std::fs::create_dir_all(&core.journal)?;
    let error = core.start().err().unwrap_or_default();
    let log = dir.join("j/core.log");
    assert!(error.contains(&log.display().to_string()), "{error}");
    std::fs::remove_dir(&core.journal)?;
    core.start()?;
    assert!(core.connect().is_some() && !core.busy());
    // A second start finds the running core.
    core.start()?;
    assert!(guard.stop()?);
    assert!(core.connect().is_none());
    Ok(())
}

static SLOW_SCRIPT: OnceLock<PathBuf> = OnceLock::new();

fn slow_core() -> std::io::Result<PathBuf> {
    SLOW_SCRIPT
        .get()
        .cloned()
        .ok_or_else(|| std::io::Error::other("no slow core script"))
}

fn write_exec(path: &Path, text: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut child = Command::new("sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()?;
    let sent = child.stdin.take().map(|mut pipe| pipe.write_all(text.as_bytes()));
    let status = child.wait()?;
    sent.transpose()?;
    if !status.success() {
        return Err(format!("writing {}: {status}", path.display()).into());
    }
    Ok(())
}

#[test]
fn a_core_that_is_slow_to_open_is_waited_for_without_blocking() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TestDir::new("kts")?;
    let guard = Guard(dir.join("r/s"));
    let script = dir.join("core.sh");
    SLOW_SCRIPT
        .set(script.clone())
        .map_err(|_| "the slow core is set twice")?;
    write_exec(
        &script,
        &format!(
            r#"#!/bin/sh
while [ ! -e "${{0%/*}}/gate" ]; do
    [ -d "${{0%/*}}" ] || exit 1
    sleep 0.05
done
exec "{}" "$@"
"#,
            env!("CARGO_BIN_EXE_kapel")
        ),
    )?;
    let mut core = TuiCore {
        program: slow_core,
        journal: dir.join("j/j.jsonl"),
        socket: guard.0.clone(),
        busy: false,
        pending: None,
    };
    core.begin_start()?;
    assert!(core.starting_secs().is_some());
    assert!(core.connect().is_none() && core.start_failed().is_none());
    std::fs::write(dir.join("gate"), "")?;
    while core.connect().is_none() {
        assert_eq!(core.start_failed(), None);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(core.starting_secs().is_none());
    assert!(guard.stop()?);
    Ok(())
}
