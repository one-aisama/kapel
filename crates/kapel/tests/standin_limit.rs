//! The stand-in claude ends itself after its time limit.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn hung_stand_in_exits_with_124() -> Result<(), Box<dyn std::error::Error>> {
    let folder = std::env::temp_dir().join(format!("kapel-standin-limit-{}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    let program = kapel::standin::install(&folder, "claude", "drain\n")?;
    let mut child = Command::new(program)
        .env("KAPEL_STANDIN_LIMIT_MS", "200")
        .stdin(Stdio::piped())
        .spawn()?;
    // Held open until the end, so that `drain` never sees the end of input.
    let input = child.stdin.take();
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    drop(input);
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(status.and_then(|s| s.code()), Some(124));
    Ok(())
}
