//! `kapel tui` starts a core on its own paths and then reaches it (R-125, R-010).
#![cfg(target_os = "linux")]

use kapel::tuicore::TuiCore;
use kapel_tui::nocore::CoreAccess;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// The temp folder and the socket of the core; both go away also after a failed assert.
struct Guard(PathBuf, PathBuf);

impl Guard {
    /// Runs `kapel stop` on the socket; true when it stopped a core.
    fn stop(&self) -> bool {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kapel"));
        command.args(["stop", "--socket"]).arg(&self.1);
        let status = command.stdout(Stdio::null()).stderr(Stdio::null()).status();
        status.is_ok_and(|status| status.success())
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.stop();
        drop(std::fs::remove_dir_all(&self.0));
    }
}

#[test]
fn a_started_core_is_reached_by_connect() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("kt-{}", std::process::id()));
    let guard = Guard(dir.clone(), dir.join("r/s"));
    let mut core = TuiCore {
        program: || Ok(env!("CARGO_BIN_EXE_kapel").into()),
        journal: dir.join("j/j.jsonl"),
        socket: guard.1.clone(),
        busy: false,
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
    assert!(guard.stop());
    assert!(core.connect().is_none());
    Ok(())
}
