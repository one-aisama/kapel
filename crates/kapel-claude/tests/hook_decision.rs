//! Test of the hook decision answers of Session: allow and deny reach only a PreToolUse hook callback.

#[allow(dead_code, reason = "this test needs only the stand-in path from the shared module")]
mod common;

use common::fake_claude;

use kapel_claude::session::{Answer, Rule, Session, SessionError};
use kapel_claude::{Incoming, outgoing as o, parse_line};
use std::time::Duration;
use tokio::time::timeout;

type R = Result<(), Box<dyn std::error::Error>>;

async fn start(mode: &str, rule: Rule) -> Result<Session, Box<dyn std::error::Error>> {
    let program = fake_claude()?;
    let program = program.to_str().ok_or("path is not UTF-8")?;
    Ok(Session::start(program, &[mode.into()], &[], &[], rule).await?)
}

/// Read until an item matches (5 s limit).
async fn find(
    s: &mut Session,
    matches: impl Fn(&Result<Incoming, SessionError>) -> bool,
) -> Result<Result<Incoming, SessionError>, Box<dyn std::error::Error>> {
    timeout(Duration::from_secs(5), async {
        loop {
            let item = s.next().await.ok_or("closed")?;
            if matches(&item) {
                return Ok(item);
            }
        }
    })
    .await?
}

/// Read until the echo of the outgoing line `want` has come.
async fn echoed(s: &mut Session, want: &str) -> R {
    let want = parse_line(want)?;
    find(s, |item| item.as_ref().is_ok_and(|r| *r == want)).await??;
    Ok(())
}

async fn silent(s: &mut Session) -> bool {
    timeout(Duration::from_millis(300), s.next()).await.is_err()
}

fn on_hook(answer: Answer) -> Rule {
    Box::new(move |r| matches!(r, Incoming::HookCallback { .. }).then(|| answer.clone()))
}

#[tokio::test]
async fn a_hook_decision_of_the_rule_reaches_the_process_whole() -> R {
    for (answer, want) in [
        (Answer::HookDeny("no".into()), o::hook_deny("q2", "no")),
        (Answer::HookAllow("yes".into()), o::hook_allow("q2", "yes")),
    ] {
        let mut s = start("hook", on_hook(answer)).await?;
        echoed(&mut s, &want).await?;
        s.close().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_hook_decision_on_a_post_tool_use_callback_is_mismatch_and_continue_answers_it() -> R {
    let decisions = [Answer::HookDeny("no".into()), Answer::HookAllow("yes".into())];
    for answer in decisions.clone() {
        let mut s = start("hook-post", on_hook(answer)).await?;
        let item = find(&mut s, Result::is_err).await?;
        let Err(SessionError::RuleMismatch(req)) = item else {
            return Err(format!("got {item:?}").into());
        };
        assert!(matches!(req.as_ref(), Incoming::HookCallback { request_id, .. } if request_id == "q2"));
        for late in decisions.clone() {
            assert!(matches!(s.answer(&req, late).await, Err(SessionError::Mismatch)));
        }
        assert!(silent(&mut s).await, "something was sent");
        s.answer(&req, Answer::Continue).await?;
        echoed(&mut s, &o::hook_continue("q2")).await?;
        s.close().await?;
    }
    Ok(())
}

#[tokio::test]
async fn hook_deny_on_a_tool_request_is_mismatch_and_sends_nothing() -> R {
    let mut s = start("ctl", Box::new(|_| None)).await?;
    let tool = find(&mut s, |item| matches!(item, Ok(Incoming::CanUseTool { .. }))).await??;
    let denied = s.answer(&tool, Answer::HookDeny("no".into())).await;
    assert!(matches!(denied, Err(SessionError::Mismatch)));
    assert!(silent(&mut s).await, "something was sent");
    s.close().await?;
    Ok(())
}
