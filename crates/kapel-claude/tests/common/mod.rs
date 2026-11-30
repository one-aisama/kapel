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

/// True while the process exists. The "nothing found" text of tasklist is localized, so only the quoted PID field of
/// a CSV row counts. A tasklist that cannot run fails the test.
#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    let filter = format!("PID eq {pid}");
    let list = std::process::Command::new("tasklist.exe")
        .args(["/FI", &filter, "/FO", "CSV", "/NH"])
        .output();
    assert!(
        list.as_ref().is_ok_and(|l| l.status.success()),
        "tasklist.exe failed: {list:?}"
    );
    let field = format!(",\"{pid}\",");
    list.is_ok_and(|l| String::from_utf8_lossy(&l.stdout).contains(&field))
}
