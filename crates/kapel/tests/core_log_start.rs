//! Every `kapel serve` run begins its part of core.log with a stamped start line holding the version (R-116).
#![cfg(unix)]

use std::fs::OpenOptions;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Runs the core on a temp journal with stderr appended to `log`, waits for its start line number `count`
/// and kills it.
fn run_once(dir: &Path, log: &Path, count: usize) -> R {
    let stderr = OpenOptions::new().create(true).append(true).open(log)?;
    let mut serve = Command::new(env!("CARGO_BIN_EXE_kapel"));
    serve.arg("serve").arg("--journal").arg(dir.join("j.jsonl"));
    serve.arg("--socket").arg(dir.join("s.sock"));
    serve
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .env("XDG_DATA_HOME", dir);
    serve.stdout(Stdio::null()).stderr(stderr);
    let mut core = serve.spawn()?;
    let started = Instant::now();
    let lines = || std::fs::read_to_string(log).map_or(0, |text| text.matches("started").count());
    while lines() < count && started.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(20));
    }
    core.kill()?;
    core.wait()?;
    Ok(())
}

#[test]
fn each_run_appends_a_stamped_start_line() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-core-log-start-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let log = dir.join("core.log");
    let ran = run_once(&dir, &log, 1).and_then(|()| run_once(&dir, &log, 2));
    let text = std::fs::read_to_string(&log);
    drop(std::fs::remove_dir_all(&dir));
    ran?;
    let text = text?;
    let lines: Vec<&str> = text.lines().filter(|line| line.contains("started")).collect();
    assert_eq!(lines.len(), 2, "{text}");
    let version = format!("kapel core {} started, pid ", env!("CARGO_PKG_VERSION"));
    for line in lines {
        let (time, rest) = line.split_once(' ').ok_or("no time")?;
        assert!(
            time.len() == 20 && time.ends_with('Z') && time.as_bytes()[4] == b'-',
            "{line}"
        );
        assert!(rest.starts_with(&version), "{line}");
    }
    assert!(text.starts_with(|c: char| c.is_ascii_digit()), "{text}");
    Ok(())
}
