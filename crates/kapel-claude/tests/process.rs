//! Test of Process against the stand-in for claude (examples/fake_claude.rs).

mod common;

use common::{alive, fake_claude};
use kapel_claude::process::{Event, Process};
use kapel_claude::{Incoming, outgoing, parse_line};
use std::process::Stdio;
use std::time::Duration;

type R = Result<(), Box<dyn std::error::Error>>;

/// Start the fake in `mode`; returns it with its pid (the fake reports it as session_id) and the stderr lines that
/// came before init (the two streams have no order between them).
async fn fake(mode: &str) -> Result<(Process, u32, Vec<String>), Box<dyn std::error::Error>> {
    let program = fake_claude()?;
    let program = program.to_str().ok_or("path is not UTF-8")?;
    let mut p = Process::spawn(program, &[mode.to_string()])?;
    let mut passed = Vec::new();
    loop {
        match next(&mut p).await?.ok_or("no init")? {
            Event::Stderr(line) => passed.push(line),
            Event::Line(Ok(Incoming::Init { session_id, .. })) => return Ok((p, session_id.parse()?, passed)),
            other => return Err(format!("not init: {other:?}").into()),
        }
    }
}

/// Next event within 5 seconds, so a broken stream fails instead of hanging.
async fn next(p: &mut Process) -> Result<Option<Event>, Box<dyn std::error::Error>> {
    Ok(tokio::time::timeout(Duration::from_secs(5), p.recv()).await?)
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

#[test]
fn alive_tells_a_running_process_from_a_waited_one() -> R {
    assert!(alive(std::process::id()));
    let mut child = std::process::Command::new(fake_claude()?)
        .arg("exit")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()?;
    let pid = child.id();
    assert!(child.wait()?.success());
    // On Windows an open handle keeps the ended process object.
    drop(child);
    assert!(!alive(pid));
    Ok(())
}

#[tokio::test]
async fn sent_line_is_written_whole_with_newline() -> R {
    let (mut p, ..) = fake("").await?;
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
async fn spawn_in_starts_the_child_in_the_given_folder() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-claude-cwd-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let program = fake_claude()?;
    let program = program.to_str().ok_or("path is not UTF-8")?;
    let mut process = Process::spawn_in(program, &["cwd".into()], Some(&dir))?;
    let mut printed = None;
    while let Some(event) = next(&mut process).await? {
        if let Event::Line(Ok(Incoming::Other(v))) = event {
            printed = v["cwd"].as_str().map(std::path::PathBuf::from);
            break;
        }
    }
    process.close().await?;
    let printed = printed.ok_or("no cwd line")?;
    assert_eq!(printed.canonicalize()?, dir.canonicalize()?);
    std::fs::remove_dir(&dir)?;
    Ok(())
}

#[tokio::test]
async fn missing_program_is_an_error() {
    assert!(Process::spawn("/nonexistent/claude", &[]).is_err());
}

#[tokio::test]
async fn recv_returns_none_when_process_closes_output() -> R {
    let (mut p, ..) = fake("exit").await?;
    assert!(next(&mut p).await?.is_none());
    Ok(())
}

#[tokio::test]
async fn close_kills_the_process() -> R {
    let (p, pid, _) = fake("hang").await?;
    assert!(alive(pid));
    p.close().await?;
    assert!(gone_within_5s(pid).await);
    Ok(())
}

#[tokio::test]
async fn drop_kills_the_process() -> R {
    let (p, pid, _) = fake("hang").await?;
    assert!(alive(pid));
    drop(p);
    assert!(gone_within_5s(pid).await);
    Ok(())
}

#[tokio::test]
async fn noise_gives_exact_stdout_events_and_stderr_survives_bad_bytes() -> R {
    let (mut p, _, mut err) = fake("noise").await?;
    let mut out = Vec::new();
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
