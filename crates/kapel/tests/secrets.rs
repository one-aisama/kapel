//! The real `kapel serve` and the program commands scrub secret values from the journal (R-102).
#![cfg(unix)]

use kapel_core::server::request;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// A guard against a hang, not a speed limit: a loaded machine can take long.
const LIMIT: Duration = Duration::from_secs(120);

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
        match request(&socket, &line.to_string(), LIMIT) {
            Ok(lines) => break lines,
            Err(e) if started.elapsed() > LIMIT => return Err(e.into()),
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
    let deadline = Instant::now() + LIMIT;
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

/// A temp folder; it goes away also after a failed assert.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

const PROJECT: &str = r#"
name = "auto-value-7654321"
plan = "plan.toml"
requirements = "requirements.md"
main_branch = "main"
units_folder = "work"
required_systems = ["linux"]
env_version = "1"
roles.executor = { model = "model-a", effort = "medium" }
roles.reviewer = { model = "model-b", effort = "high" }
"#;

#[test]
fn a_program_command_scrubs_its_journal_and_refuses_a_bad_config() -> Result<(), Box<dyn std::error::Error>> {
    let dir = Folder(std::env::temp_dir().join(format!("kapel-secrets-cli-{}", std::process::id())));
    let root = &dir.0;
    std::fs::create_dir_all(root.join(".kapel"))?;
    std::fs::create_dir_all(root.join("kapel"))?;
    std::fs::write(root.join(".kapel/project.toml"), PROJECT)?;
    std::fs::write(root.join("plan.toml"), "wave = 1")?;
    std::fs::write(root.join("requirements.md"), "")?;
    let secret = "auto-value-7654321";
    let register = |journal: &str| {
        Command::new(env!("CARGO_BIN_EXE_kapel"))
            .args(["register", "--kind", "new", "--project"])
            .arg(root)
            .arg("--journal")
            .arg(root.join(journal))
            .arg("--socket")
            .arg(root.join("s.sock"))
            .env("HOME", root)
            .env("XDG_CONFIG_HOME", root)
            .env("MY_API_TOKEN", secret)
            .output()
    };
    let done = register("j.jsonl")?;
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    let text = std::fs::read_to_string(root.join("j.jsonl"))?;
    assert!(!text.contains(secret), "a secret value is in the journal");
    assert!(text.contains("secret:MY_API_TOKEN"));
    std::fs::write(root.join("kapel/config.toml"), "secret_env = 1")?;
    let refused = register("bad.jsonl")?;
    let error = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(refused.status.code(), Some(1), "{error}");
    assert!(error.contains("secret_env must be a list of names"), "{error}");
    assert!(!root.join("bad.jsonl").exists());
    Ok(())
}
