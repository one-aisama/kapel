//! Test: send errors for a message and an interrupt on a closed pipe (one process per test).

#[allow(dead_code, reason = "this test needs only the path of the stand-in")]
mod common;

use common::fake_claude;
use kapel_claude::Incoming;
use kapel_claude::session::Session;
use std::time::Duration;
use tokio::time::timeout;

type R = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
async fn a_send_error_of_a_message_or_interrupt_comes_up() -> R {
    let program = fake_claude()?;
    let program = program.to_str().ok_or("path is not UTF-8")?;
    let mut s = Session::start(program, &["closed".into()], &[], &[], Box::new(|_| None)).await?;
    timeout(Duration::from_secs(5), async {
        while let Some(Ok(r)) = s.next().await {
            if matches!(r, Incoming::CanUseTool { .. }) {
                break;
            }
        }
    })
    .await?;
    assert!(s.send_user_message("y").await.is_err());
    assert!(s.interrupt().await.is_err());
    s.close().await?;
    Ok(())
}
