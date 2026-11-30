//! Test: a write error on a closed pipe comes out of `next()` (one process per test).

#[allow(dead_code, reason = "this test needs only the path of the stand-in")]
mod common;

use common::fake_claude;
use kapel_claude::session::{Answer, Rule, Session, SessionError};
use std::time::Duration;
use tokio::time::timeout;

type R = Result<(), Box<dyn std::error::Error>>;

#[tokio::test]
async fn a_send_error_comes_out_of_next() -> R {
    let program = fake_claude()?;
    let program = program.to_str().ok_or("path is not UTF-8")?;
    // No condition: the rule must be called on can_use_tool only (on init it would give Mismatch).
    let rule: Rule = Box::new(|_| Some(Answer::Allow));
    let mut s = Session::start(program, &["closed".into()], &[], &[], rule).await?;
    let item = timeout(Duration::from_secs(5), async {
        loop {
            match s.next().await {
                Some(Ok(_)) => continue,
                other => return other,
            }
        }
    })
    .await?;
    assert!(matches!(item, Some(Err(SessionError::Process(_)))), "got {item:?}");
    s.close().await?;
    Ok(())
}
