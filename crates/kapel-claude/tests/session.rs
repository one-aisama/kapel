//! Test of Session against the stand-in for claude (examples/fake_claude.rs): whole answers, hooks, mismatch.

mod common;

use common::{alive, fake_claude};

use kapel_claude::outgoing::{self as o, HookSpec};
use kapel_claude::process::ProcessError;
use kapel_claude::session::{Answer, Rule, Session, SessionError};
use kapel_claude::{Incoming, parse_line};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::time::timeout;

type R = Result<(), Box<dyn std::error::Error>>;

/// Path of the stand-in, as `Session::start` takes it.
fn program() -> Result<String, Box<dyn std::error::Error>> {
    Ok(fake_claude()?.to_str().ok_or("path is not UTF-8")?.to_string())
}

async fn start(rule: Rule) -> Result<Session, Box<dyn std::error::Error>> {
    let args = ["ctl".into(), "--resume".into(), "abc".into()];
    Ok(Session::start(&program()?, &args, &[], &[], rule).await?)
}

/// Read lines until one equals the outgoing line `want` (5 s limit).
async fn until(s: &mut Session, want: &str) -> R {
    let want = parse_line(want)?;
    timeout(Duration::from_secs(5), async {
        while let Some(item) = s.next().await {
            if item? == want {
                return Ok(());
            }
        }
        Err("closed".into())
    })
    .await?
}

/// Read until the tool request (q1) has come.
async fn request(s: &mut Session) -> Result<Incoming, Box<dyn std::error::Error>> {
    timeout(Duration::from_secs(5), async {
        loop {
            let r = s.next().await.ok_or("closed")??;
            if matches!(r, Incoming::CanUseTool { .. }) {
                return Ok(r);
            }
        }
    })
    .await?
}

#[tokio::test]
async fn rule_answers_reach_the_process_whole() -> R {
    let rule: Rule = Box::new(|r| matches!(r, Incoming::CanUseTool { .. }).then(|| Answer::Deny("no".into())));
    let mut s = start(rule).await?;
    until(&mut s, &o::initialize("bm-0", &[])).await?;
    until(&mut s, &o::deny_tool("q1", "no")).await?;
    s.close().await?;
    let rule: Rule = Box::new(|r| matches!(r, Incoming::CanUseTool { .. }).then_some(Answer::Allow));
    let mut s = start(rule).await?;
    until(&mut s, &o::allow_tool("q1", &json!({"command":"ls"}))).await?;
    s.close().await?;
    Ok(())
}

#[tokio::test]
async fn a_pair_that_does_not_fit_is_an_error_and_sends_nothing() -> R {
    let mut s = start(Box::new(|_| None)).await?;
    request(&mut s).await?;
    let other = Incoming::Other(json!({}));
    assert!(matches!(
        s.answer(&other, Answer::Allow).await,
        Err(SessionError::Mismatch)
    ));
    assert!(
        timeout(Duration::from_millis(300), s.next()).await.is_err(),
        "something was sent"
    );
    s.close().await?;
    Ok(())
}

#[tokio::test]
async fn without_an_answer_the_session_stays_silent_then_answers_late() -> R {
    let mut s = start(Box::new(|_| None)).await?;
    let tool = request(&mut s).await?;
    assert!(
        timeout(Duration::from_millis(300), s.next()).await.is_err(),
        "session spoke on its own"
    );
    s.answer(&tool, Answer::Allow).await?;
    until(&mut s, &o::allow_tool("q1", &json!({"command":"ls"}))).await?;
    s.close().await?;
    Ok(())
}

fn hooks() -> Vec<HookSpec> {
    vec![HookSpec {
        event: "PreToolUse".into(),
        matcher: "Bash".into(),
        callback_ids: vec!["hook_0".into()],
    }]
}

async fn start_hook(rule: Rule) -> Result<Session, Box<dyn std::error::Error>> {
    Ok(Session::start(&program()?, &["hook".into()], &hooks(), &[], rule).await?)
}

#[tokio::test]
async fn hooks_go_into_initialize_and_continue_carries_its_own_id() -> R {
    let rule: Rule = Box::new(|r| matches!(r, Incoming::HookCallback { .. }).then_some(Answer::Continue));
    let mut s = start_hook(rule).await?;
    until(&mut s, &o::initialize("bm-0", &hooks())).await?;
    until(&mut s, &o::hook_continue("q2")).await?;
    s.close().await?;
    Ok(())
}

#[tokio::test]
async fn deny_on_a_hook_and_continue_on_a_tool_are_mismatch_and_send_nothing() -> R {
    let mut s = start_hook(Box::new(|_| None)).await?;
    let (mut tool, mut hook) = (None, None);
    timeout(Duration::from_secs(5), async {
        while hook.is_none() {
            match s.next().await.ok_or("closed")?? {
                r @ Incoming::CanUseTool { .. } => tool = Some(r),
                r @ Incoming::HookCallback { .. } => hook = Some(r),
                _ => {}
            }
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await??;
    let (tool, hook) = (tool.ok_or("no tool")?, hook.ok_or("no hook")?);
    assert!(matches!(
        s.answer(&hook, Answer::Deny("x".into())).await,
        Err(SessionError::Mismatch)
    ));
    assert!(matches!(
        s.answer(&tool, Answer::Continue).await,
        Err(SessionError::Mismatch)
    ));
    assert!(
        timeout(Duration::from_millis(300), s.next()).await.is_err(),
        "something was sent"
    );
    s.close().await?;
    Ok(())
}

#[tokio::test]
async fn user_message_and_interrupts_reach_the_process_whole_with_distinct_ids() -> R {
    let mut s = Session::start(&program()?, &["wrap".into()], &[], &[], Box::new(|_| None)).await?;
    s.send_user_message("hello").await?;
    let sent: serde_json::Value = serde_json::from_str(&o::user_message("hello"))?;
    until(&mut s, &json!({"type":"echo","line":sent}).to_string()).await?;
    s.interrupt().await?;
    s.interrupt().await?;
    for id in ["bm-1", "bm-2"] {
        let sent: serde_json::Value = serde_json::from_str(&o::interrupt(id))?;
        until(&mut s, &json!({"type":"echo","line":sent}).to_string()).await?;
    }
    s.close().await?;
    Ok(())
}

#[tokio::test]
async fn resume_argument_reaches_the_process() -> R {
    let args = ["args".into(), "--resume".into(), "abc".into()];
    let mut s = Session::start(&program()?, &args, &[], &[], Box::new(|_| None)).await?;
    let line = parse_line(r#"{"type":"system","subtype":"args","args":"args --resume abc"}"#)?;
    timeout(Duration::from_secs(5), async {
        while let Some(item) = s.next().await {
            if item? == line {
                return Ok::<_, Box<dyn std::error::Error>>(());
            }
        }
        Err("no args line".into())
    })
    .await??;
    s.close().await?;
    Ok(())
}

/// Read until `next()` fails with `RuleMismatch` and return its request (5 s limit).
async fn rule_mismatch(s: &mut Session) -> Result<Incoming, Box<dyn std::error::Error>> {
    timeout(Duration::from_secs(5), async {
        loop {
            match s.next().await.ok_or("closed")? {
                Err(SessionError::RuleMismatch(req)) => return Ok(*req),
                Err(e) => return Err(e.into()),
                Ok(_) => {}
            }
        }
    })
    .await?
}

#[tokio::test]
async fn a_rule_answer_that_does_not_fit_returns_the_request_and_it_is_answered_late() -> R {
    let mut s = start(Box::new(|_| Some(Answer::Continue))).await?;
    let req = rule_mismatch(&mut s).await?;
    let want = parse_line(
        r#"{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}"#,
    )?;
    assert_eq!(req, want);
    s.answer(&req, Answer::Allow).await?;
    until(&mut s, &o::allow_tool("q1", &json!({"command":"ls"}))).await?;
    s.close().await?;
    Ok(())
}

#[tokio::test]
async fn allow_on_a_hook_from_the_rule_is_mismatch_with_the_hook_and_sends_nothing() -> R {
    let rule: Rule = Box::new(|r| matches!(r, Incoming::HookCallback { .. }).then_some(Answer::Allow));
    let mut s = start_hook(rule).await?;
    let req = rule_mismatch(&mut s).await?;
    assert!(matches!(&req, Incoming::HookCallback { request_id, .. } if request_id == "q2"));
    assert!(matches!(
        s.answer(&req, Answer::Allow).await,
        Err(SessionError::Mismatch)
    ));
    assert!(
        timeout(Duration::from_millis(300), s.next()).await.is_err(),
        "something was sent"
    );
    s.close().await?;
    Ok(())
}

/// Fake process: prints `init` with the given capabilities (session_id is its pid) and stays alive.
async fn init_with(caps: &str, required: &[&str]) -> Result<Session, Box<dyn std::error::Error>> {
    let req: Vec<String> = required.iter().map(|s| s.to_string()).collect();
    let args = ["caps".into(), caps.into()];
    let s = Session::start(&program()?, &args, &[], &req, Box::new(|_| None)).await?;
    Ok(s)
}

#[tokio::test]
async fn init_with_all_required_capabilities_passes() -> R {
    let mut s = init_with(r#"["x","y"]"#, &["x"]).await?;
    let first = timeout(Duration::from_secs(5), s.next()).await?.ok_or("closed")??;
    assert!(matches!(first, Incoming::Init { .. }));
    s.close().await?;
    Ok(())
}

#[tokio::test]
async fn init_without_a_required_capability_names_it_and_kills_the_process() -> R {
    let mut s = init_with(r#"["x"]"#, &["x", "y", "z"]).await?;
    let item = timeout(Duration::from_secs(5), s.next()).await?;
    let Some(Err(SessionError::MissingCapabilities(m))) = item else {
        return Err(format!("got {item:?}").into());
    };
    assert_eq!(m, ["y", "z"]);
    assert!(
        timeout(Duration::from_secs(5), s.next()).await?.is_none(),
        "process still sends"
    );
    Ok(())
}

#[tokio::test]
async fn stderr_before_init_neither_stands_in_for_it_nor_blocks_it() -> R {
    let args = ["err-first".into()];
    let mut s = Session::start(&program()?, &args, &[], &[], Box::new(|_| None)).await?;
    let first = timeout(Duration::from_secs(5), s.next()).await?.ok_or("closed")??;
    assert!(matches!(first, Incoming::Init { .. }));
    s.close().await?;
    let mut s = Session::start(&program()?, &args, &[], &["y".into()], Box::new(|_| None)).await?;
    let item = timeout(Duration::from_secs(5), s.next()).await?;
    let Some(Err(SessionError::MissingCapabilities(m))) = item else {
        return Err(format!("got {item:?}").into());
    };
    assert_eq!(m, ["y"]);
    Ok(())
}

/// Pid the fake process wrote to `file`, and whether that process is gone within 5 seconds.
async fn gone_within_5s(file: &std::path::Path) -> Result<bool, Box<dyn std::error::Error>> {
    let pid: u32 = std::fs::read_to_string(file)?.trim().parse()?;
    for _ in 0..100 {
        if !alive(pid) {
            return Ok(true);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(false)
}

#[tokio::test]
async fn after_the_closing_error_lines_left_in_the_channel_do_not_reach_the_rule() -> R {
    let pid_file = std::env::temp_dir().join(format!("bm-u023-cap-{}", std::process::id()));
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let rule: Rule = Box::new(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
        None
    });
    let file = pid_file.to_str().ok_or("path is not UTF-8")?;
    let args = ["pid-ask".into(), file.into()];
    let mut s = Session::start(&program()?, &args, &[], &["y".into()], rule).await?;
    let first = timeout(Duration::from_secs(5), s.next()).await?;
    assert!(matches!(first, Some(Err(SessionError::MissingCapabilities(_)))));
    assert!(timeout(Duration::from_secs(5), s.next()).await?.is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 0, "the rule was called after the close");
    let gone = gone_within_5s(&pid_file).await;
    let _ = std::fs::remove_file(&pid_file);
    assert!(gone?, "process still alive after the closing error");
    Ok(())
}

#[tokio::test]
async fn a_read_error_closes_the_process_and_then_only_none_even_if_it_lives() -> R {
    let pid_file = std::env::temp_dir().join(format!("bm-u023-read-{}", std::process::id()));
    let file = pid_file.to_str().ok_or("path is not UTF-8")?;
    let args = ["pid-bad".into(), file.into()];
    let mut s = Session::start(&program()?, &args, &[], &[], Box::new(|_| None)).await?;
    let first = timeout(Duration::from_secs(5), s.next()).await?;
    assert!(matches!(first, Some(Err(SessionError::Process(ProcessError::Io(_))))));
    assert!(timeout(Duration::from_secs(5), s.next()).await?.is_none());
    let gone = gone_within_5s(&pid_file).await;
    let _ = std::fs::remove_file(&pid_file);
    assert!(gone?, "process still alive after the read error");
    Ok(())
}

#[tokio::test]
async fn the_rule_answers_an_mcp_message_and_only_mcp_fits_it() -> R {
    let reply = json!({"jsonrpc":"2.0","id":0,"result":{}});
    let answer = Answer::Mcp(reply.clone());
    let rule: Rule = Box::new(move |r| matches!(r, Incoming::McpMessage { .. }).then(|| answer.clone()));
    let mut s = Session::start(&program()?, &["serve".into()], &[], &[], rule).await?;
    let limit = Duration::from_secs(5);
    let asked = timeout(limit, s.next()).await?.ok_or("closed")??;
    assert!(matches!(&asked, Incoming::McpMessage { server_name, .. } if server_name == "kapel"));
    let echo = timeout(limit, s.next()).await?.ok_or("closed")??;
    let want: Value = serde_json::from_str(&o::mcp_response("q3", &reply))?;
    assert!(matches!(&echo, Incoming::Other(v) if v["got"] == want));
    let wrong = s.answer(&asked, Answer::Allow).await;
    assert!(matches!(wrong, Err(SessionError::Mismatch)));
    let wrong = s.answer(&echo, Answer::Mcp(reply)).await;
    assert!(matches!(wrong, Err(SessionError::Mismatch)));
    s.close().await?;
    Ok(())
}

#[tokio::test]
async fn start_in_a_missing_folder_is_an_error() -> R {
    let missing = std::env::temp_dir().join(format!("kapel-claude-missing-{}", std::process::id()));
    let rule: Rule = Box::new(|_| None);
    let started = Session::start_in(&program()?, &[], &[], &[], rule, Some(&missing)).await;
    assert!(matches!(started, Err(ProcessError::Io(_))));
    Ok(())
}
