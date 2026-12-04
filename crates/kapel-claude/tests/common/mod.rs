//! Shared by the process tests: where the built stand-in for claude is, and whether a process is alive.

use std::path::PathBuf;

/// The built `examples/fake_claude.rs`: test binaries lie in `deps`, the examples next to that folder.
pub fn fake_claude() -> Result<PathBuf, Box<dyn std::error::Error>> {
    let test = std::env::current_exe()?;
    let build = test.parent().and_then(|deps| deps.parent());
    let name = format!("fake_claude{}", std::env::consts::EXE_SUFFIX);
    Ok(build.ok_or("no build folder")?.join("examples").join(name))
}

/// True while the process exists and is not a zombie.
#[cfg(not(windows))]
pub fn alive(pid: u32) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    !stat.is_empty() && !stat.contains(") Z")
}

/// True while the process exists. Asks the process API: tasklist.exe is refused under a restricted token.
#[cfg(windows)]
#[allow(
    clippy::expect_used,
    reason = "no answer without a System: either one would let an assertion pass unchecked"
)]
pub fn alive(pid: u32) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

    let pid = Pid::from_u32(pid);
    let mut system = System::new().expect("cannot create System");
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing());
    system.process(pid).is_some()
}
