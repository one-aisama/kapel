//! Test of Process against the fake process fake_claude.sh.

use kapel_claude::process::{Event, Process};
use kapel_claude::{Incoming, outgoing, parse_line};
use std::time::Duration;

type R = Result<(), Box<dyn std::error::Error>>;

/// Start the fake in `mode`; returns it with its pid (the fake reports it as session_id).
async fn fake(mode: &str) -> Result<(Process, u32), Box<dyn std::error::Error>> {
    let script = format!("{}/tests/fake_claude.sh", env!("CARGO_MANIFEST_DIR"));
    let mut p = Process::spawn("sh", &[script, mode.to_string()])?;
    match next(&mut p).await?.ok_or("no init")? {
        Event::Line(Ok(Incoming::Init { session_id, .. })) => Ok((p, session_id.parse()?)),
        other => Err(format!("not init: {other:?}").into()),
    }
}

/// Next event within 5 seconds, so a broken stream fails instead of hanging.
async fn next(p: &mut Process) -> Result<Option<Event>, Box<dyn std::error::Error>> {
    Ok(tokio::time::timeout(Duration::from_secs(5), p.recv()).await?)
}

/// True while the process exists and is not a zombie.
fn alive(pid: u32) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    !stat.is_empty() && !stat.contains(") Z")
}

async fn gone_within_5s(pid: u32) -> bool {
    for _ in 0..100 {
        if !alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[tokio::test]
async fn sent_line_is_written_whole_with_newline() -> R {
    let (mut p, _) = fake("").await?;
    let line = outgoing::user_message("hi");
    p.send(&line).await?;
    let Some(Event::Line(echoed)) = next(&mut p).await? else {
        return Err("no echo".into());
    };
    assert_eq!(echoed?, parse_line(&line)?);
    p.close().await?;
    Ok(())
}

#[tokio::test]
async fn missing_program_is_an_error() {
    assert!(Process::spawn("/nonexistent/claude", &[]).is_err());
}

#[tokio::test]
async fn recv_returns_none_when_process_closes_output() -> R {
    let (mut p, _) = fake("exit").await?;
    assert!(next(&mut p).await?.is_none());
    Ok(())
}

#[tokio::test]
async fn close_kills_the_process() -> R {
    let (p, pid) = fake("hang").await?;
    assert!(alive(pid));
    p.close().await?;
    assert!(gone_within_5s(pid).await);
    Ok(())
}

#[tokio::test]
async fn drop_kills_the_process() -> R {
    let (p, pid) = fake("hang").await?;
    assert!(alive(pid));
    drop(p);
    assert!(gone_within_5s(pid).await);
    Ok(())
}

#[tokio::test]
async fn noise_gives_exact_stdout_events_and_stderr_survives_bad_bytes() -> R {
    let (mut p, _) = fake("noise").await?;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    while let Some(ev) = next(&mut p).await? {
        match ev {
            Event::Line(Err(_)) => out.push("parse_error"),
            Event::Line(Ok(_)) => out.push("line"),
            Event::ReadError(_) => out.push("read_error"),
            Event::Stderr(s) => err.push(s),
        }
    }
    // The empty line yields nothing; the read error is the last stdout event.
    assert_eq!(out, ["parse_error", "line", "read_error"]);
    assert_eq!(err, ["boom", "\u{fffd}", "after-bad"]);
    Ok(())
}
