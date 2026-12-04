//! The source of `kapel tui` against a real served core: live when it answers, offline without it (R-010, R-125).
#![cfg(target_os = "linux")]

use kapel_core::client::CoreLink;
use kapel_tui::cli::source;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

/// The temp folder and the served core; both are removed also after a failed assert.
struct Served(PathBuf, Option<Child>);

impl Drop for Served {
    fn drop(&mut self) {
        if let Some(child) = &mut self.1 {
            drop((child.kill(), child.wait()));
        }
        drop(std::fs::remove_dir_all(&self.0));
    }
}

#[test]
fn the_source_is_live_with_a_served_core_and_offline_without_one() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("kapel-tui-live-{}", std::process::id()));
    let mut served = Served(dir.clone(), None);
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    std::fs::write(repo.join(".kapel/project.toml"), PROJECT)?;
    std::fs::write(repo.join("plan.toml"), "wave = 1\n")?;
    std::fs::write(repo.join("reqs.md"), "### R-001 One\n")?;
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let link = || Some(CoreLink::new(socket.clone(), Duration::from_secs(5)));
    let registered = Command::new(env!("CARGO_BIN_EXE_kapel"))
        .args(["register", "--kind", "new", "--project"])
        .arg(&repo)
        .arg("--journal")
        .arg(&journal)
        .arg("--socket")
        .arg(&socket)
        .status()?;
    assert!(registered.success());
    let offline = source(link());

    // XFSZ is ignored, so that a write past the file size limit set below fails instead of killing the core.
    let script = "trap '' XFSZ; exec \"$0\" serve --journal \"$1\" --socket \"$2\"";
    let child = Command::new("sh")
        .args(["-c", script, env!("CARGO_BIN_EXE_kapel")])
        .args([&journal, &socket])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let pid = child.id().to_string();
    served.1 = Some(child);
    for _ in 0..500 {
        if UnixStream::connect(&socket).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Chosen without a core, the offline source shows nothing also once one is served.
    assert!(offline.projects().is_empty());
    let mut live = source(link());
    let names: Vec<_> = live.projects().into_iter().map(|row| row.name).collect();
    assert_eq!(names, ["sample"]);
    assert_eq!(live.journal_fault(), None);
    // No file may grow under the started core: its next journal write fails for real and shows in its health.
    let limited = Command::new("prlimit").args(["--pid", &pid, "--fsize=0"]).status()?;
    assert!(limited.success());
    assert!(live.archive_project("sample").is_err());
    assert!(live.journal_fault().is_some_and(|fault| !fault.is_empty()));
    Ok(())
}
