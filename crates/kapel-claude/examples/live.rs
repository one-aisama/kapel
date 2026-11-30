//! Live check: the example drives a real Claude Code session through the public API of the crate.

use kapel_claude::Incoming::{CanUseTool, HookCallback, Init, Other, Result as Res, Turn as T};
use kapel_claude::Turn;
use kapel_claude::outgoing::HookSpec;
use kapel_claude::session::{Answer, Rule, Session};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};
const FLAGS: &str = "--output-format stream-json --verbose --input-format stream-json --model haiku \
--permission-prompt-tool stdio --permission-mode default --setting-sources=";
const NEED: &str = "interrupt_receipt_v1";
const LIMIT: Duration = Duration::from_secs(150);
const CMD1: &str = "hostname > host1.txt";
const CMD3: &str = "python3 -c 'import time; time.sleep(60)'";
// Counters shared with the rule: turn number, hooks seen, Bash allowed, Bash denied.
static TURN: AtomicUsize = AtomicUsize::new(0);
static HOOKS: AtomicUsize = AtomicUsize::new(0);
static ALLOWED: AtomicUsize = AtomicUsize::new(0);
static DENIED: AtomicUsize = AtomicUsize::new(0);
/// What one turn gave: `init` data, reply text, result subtype, marker "Request interrupted" arrived, turn time.
#[derive(Default)]
struct Out {
    sid: String,
    caps: Vec<String>,
    text: String,
    result: Option<String>,
    marker: bool,
    took: Duration,
}

fn rule() -> Rule {
    Box::new(|req| match req {
        HookCallback { .. } => Some(Answer::Continue).inspect(|_| _ = HOOKS.fetch_add(1, SeqCst)),
        // Turn 2 and the resumed session (turn 4) deny every tool; only Bash requests are counted.
        CanUseTool { tool_name, .. } if matches!(TURN.load(SeqCst), 2 | 4) => {
            DENIED.fetch_add((tool_name == "Bash") as usize, SeqCst);
            Some(Answer::Deny("Denied by Kapel live check".into()))
        }
        // Turns 1 and 3: allow only Bash whose input.command equals the expected command of the
        // turn (exact string match, no substring), anything else is denied with a reason.
        CanUseTool { tool_name, input, .. } => {
            let want = if TURN.load(SeqCst) == 1 { CMD1 } else { CMD3 };
            if tool_name == "Bash" && input["command"].as_str() == Some(want) {
                ALLOWED.fetch_add(1, SeqCst);
                return Some(Answer::Allow);
            }
            Some(Answer::Deny(format!(
                "Only the expected Bash command is allowed: {want}"
            )))
        }
        _ => None,
    })
}

/// Send one message and read until `result`; with `interrupt`, interrupt once the long command has started.
async fn run_turn(s: &mut Session, msg: &str, interrupt: bool, out: &mut Out) -> Result<(), String> {
    s.send_user_message(msg).await.map_err(|e| e.to_string())?;
    (out.result, out.marker) = (None, false);
    // `interrupt` is spent by `mem::take` on `task_started`, so the interrupt is sent only once.
    let (mut interrupt, start) = (interrupt, Instant::now());
    let read = async {
        while out.result.is_none() {
            match s.next().await.ok_or("stream closed")?.map_err(|e| e.to_string())? {
                Init {
                    session_id,
                    capabilities,
                    ..
                } => (out.sid, out.caps) = (session_id, capabilities),
                Res { subtype, .. } => out.result = Some(subtype),
                T(Turn::Message { role, text, .. }) => {
                    // The interrupted tool call leaves this marker text in a user message.
                    if role == "user" {
                        out.marker |= text.iter().any(|t| t.contains("Request interrupted"));
                    }
                    if role == "assistant" {
                        out.text.push_str(&text.join("\n"));
                    }
                }
                // `task_started` arrives after our answer to CanUseTool: the command is running.
                Other(v) if v["subtype"] == "task_started" && std::mem::take(&mut interrupt) => {
                    s.interrupt().await.map_err(|e| e.to_string())?;
                }
                _ => {}
            }
        }
        Ok::<(), String>(())
    };
    let r = tokio::time::timeout(LIMIT, read).await.map_err(|_| "timeout")?;
    out.took = start.elapsed();
    r
}

async fn open(cmd: &[String], extra: &str, hooks: &[HookSpec]) -> Result<Session, String> {
    let mut args = cmd[1..].to_vec();
    args.extend(format!("{FLAGS} {extra}").split_whitespace().map(String::from));
    let need = [NEED.to_string()];
    Session::start(&cmd[0], &args, hooks, &need, rule())
        .await
        .map_err(|e| e.to_string())
}

type Checks = Vec<(bool, String)>;
fn ck(c: &mut Checks, ok: bool, what: &str, why: impl std::fmt::Debug) {
    c.push((ok, format!("{what} — {why:?}")));
}
fn n(a: &AtomicUsize) -> usize {
    a.load(SeqCst)
}

async fn first(cmd: &[String], out: &mut Out, c: &mut Checks) -> Result<(), String> {
    let hook = HookSpec {
        event: "PreToolUse".into(),
        matcher: "Bash".into(),
        callback_ids: vec!["hook_0".into()],
    };
    let mut s = open(cmd, "", &[hook]).await?;
    let say = |h: &str| format!("Use the Bash tool to run exactly: hostname > {h}, then reply DONE");
    TURN.store(1, SeqCst);
    run_turn(&mut s, &say("host1.txt"), false, out).await?;
    let ok = n(&ALLOWED) >= 1 && out.result.as_deref() == Some("success");
    ck(c, n(&HOOKS) >= 1, "hook arrived (HookCallback count)", n(&HOOKS));
    ck(c, ok, "Bash allowed (Allow, result)", (n(&ALLOWED), &out.result));
    ck(c, out.caps.contains(&NEED.into()), "capabilities (init)", &out.caps);
    TURN.store(2, SeqCst);
    run_turn(&mut s, &say("host2.txt"), false, out).await?;
    ck(c, n(&DENIED) >= 1, "Bash denial sent (Deny)", n(&DENIED));
    TURN.store(3, SeqCst);
    let slow = format!("Use the Bash tool to run exactly: {CMD3} then reply FINISHED");
    run_turn(&mut s, &slow, true, out).await?;
    // Interrupted: the marker text came, and the turn ended long before the 60 s command would.
    let ok = out.marker && out.took < Duration::from_secs(40);
    ck(c, ok, "interrupt ended the turn (marker, time)", (out.marker, out.took));
    s.close().await.map_err(|e| e.to_string())
}

async fn second(cmd: &[String], out: &mut Out, c: &mut Checks) -> Result<(), String> {
    let first_sid = std::mem::take(&mut out.sid);
    out.text.clear();
    let mut s = open(cmd, &format!("--resume {first_sid}"), &[]).await?;
    TURN.store(4, SeqCst);
    let q = "Without using any tools: what exact command did you run with Bash in the first turn? Reply with the command only.";
    run_turn(&mut s, q, false, out).await?;
    let ok = out.text.contains("host1.txt") && out.sid == first_sid;
    let why = (out.text.trim(), &first_sid, &out.sid);
    ck(c, ok, "resumed session remembers the first turn", why);
    s.close().await.map_err(|e| e.to_string())
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let cmd: Vec<String> = std::env::args().skip(1).collect();
    if cmd.is_empty() {
        eprintln!("usage: live <launch command...>");
        std::process::exit(2);
    }
    let (mut out, mut cs) = (Out::default(), Checks::new());
    if let Err(e) = first(&cmd, &mut out, &mut cs).await {
        ck(&mut cs, false, "session 1", e);
    }
    if out.sid.is_empty() {
        ck(&mut cs, false, "session 2", "no session id from init");
    } else if let Err(e) = second(&cmd, &mut out, &mut cs).await {
        ck(&mut cs, false, "session 2", e);
    }
    for (ok, what) in &cs {
        println!("{} {what}", if *ok { "YES" } else { "NO" });
    }
    std::process::exit(if cs.iter().all(|c| c.0) { 0 } else { 1 });
}
