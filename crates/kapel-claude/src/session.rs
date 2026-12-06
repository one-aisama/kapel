//! Claude Code session: initialize with hooks, user message, interrupt, rule answers to requests.

use crate::capabilities::missing;
use crate::incoming::{Incoming, ParseError};
use crate::outgoing::{self, HookSpec};
use crate::process::{Event, Process, ProcessError};
use std::path::Path;

/// Session failure: process I/O, an unparsable line, or an answer that does not fit the request.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Process(#[from] ProcessError),
    #[error(transparent)]
    Parse(#[from] ParseError),
    /// `init` lacks required capabilities; the process is closed.
    #[error("missing capabilities: {}", .0.join(", "))]
    MissingCapabilities(Vec<String>),
    #[error("answer does not fit the request")]
    Mismatch,
    /// The rule's answer did not fit its request; the request is handed back to be answered via `answer()`.
    #[error("rule answer does not fit the request")]
    RuleMismatch(Box<Incoming>),
}

/// A rule's answer to a `can_use_tool`, `hook_callback` or `mcp_message` request.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Allow,
    /// Allow a `can_use_tool` with this updated input instead of the original.
    AllowWith(serde_json::Value),
    Deny(String),
    Continue,
    /// Allow the tool call of a `PreToolUse` hook callback, with a reason.
    HookAllow(String),
    /// Deny the tool call of a `PreToolUse` hook callback, with a reason.
    HookDeny(String),
    /// The JSON-RPC reply to an `mcp_message`.
    Mcp(serde_json::Value),
}

/// The outside rule: request in, answer out; `None` means "no answer yet".
pub type Rule = Box<dyn FnMut(&Incoming) -> Option<Answer> + Send>;

/// A Claude Code session; never answers a request on its own.
pub struct Session {
    process: Process,
    rule: Rule,
    required: Vec<String>,
    next_id: u32,
    /// Set once an error closed the process: `next` gives only `None` after that.
    closed: bool,
}

impl Session {
    /// Start `program args…` (the caller puts `--resume <id>` into `args`) and send `initialize`; `init` must list every `required` capability.
    pub async fn start(
        program: &str,
        args: &[String],
        hooks: &[HookSpec],
        required: &[String],
        rule: Rule,
    ) -> Result<Self, ProcessError> {
        Self::start_in(program, args, hooks, required, rule, None).await
    }

    /// Like `start`, with `cwd` as the process's working folder when given.
    pub async fn start_in(
        program: &str,
        args: &[String],
        hooks: &[HookSpec],
        required: &[String],
        rule: Rule,
        cwd: Option<&Path>,
    ) -> Result<Self, ProcessError> {
        let mut process = Process::spawn_in(program, args, cwd)?;
        process.send(&outgoing::initialize("bm-0", hooks)).await?;
        Ok(Self {
            process,
            rule,
            required: required.to_vec(),
            next_id: 1,
            closed: false,
        })
    }

    /// Next line (`init` without a required capability, or a read error, closes the process and gives the error; after that only `None`; a rule answer that does not fit gives `RuleMismatch` with the request); only `can_use_tool`, `hook_callback` and `mcp_message` go to the rule, and is answered only if the rule answers.
    pub async fn next(&mut self) -> Option<Result<Incoming, SessionError>> {
        if self.closed {
            return None;
        }
        let req = loop {
            match self.process.recv().await? {
                Event::Line(Ok(r)) => break r,
                Event::Line(Err(e)) => return Some(Err(e.into())),
                Event::Stderr(_) => {}
                Event::ReadError(e) => {
                    self.closed = true;
                    let _ = self.process.kill().await;
                    return Some(Err(ProcessError::Io(e).into()));
                }
            }
        };
        if let Incoming::Init { capabilities, .. } = &req {
            let lacking = missing(&self.required, capabilities);
            if !lacking.is_empty() {
                self.closed = true;
                let _ = self.process.kill().await;
                return Some(Err(SessionError::MissingCapabilities(lacking)));
            }
        }
        if matches!(
            req,
            Incoming::CanUseTool { .. } | Incoming::HookCallback { .. } | Incoming::McpMessage { .. }
        ) && let Some(answer) = (self.rule)(&req)
            && let Err(e) = self.answer(&req, answer).await
        {
            return Some(Err(match e {
                SessionError::Mismatch => SessionError::RuleMismatch(Box::new(req)),
                e => e,
            }));
        }
        Some(Ok(req))
    }

    /// Answer a request later (when the rule returned `None`); a request that does not fit is `Mismatch`.
    pub async fn answer(&mut self, req: &Incoming, answer: Answer) -> Result<(), SessionError> {
        let line = match (req, answer) {
            (Incoming::CanUseTool { request_id, input, .. }, Answer::Allow) => outgoing::allow_tool(request_id, input),
            (Incoming::CanUseTool { request_id, .. }, Answer::AllowWith(v)) => outgoing::allow_tool(request_id, &v),
            (Incoming::CanUseTool { request_id, .. }, Answer::Deny(m)) => outgoing::deny_tool(request_id, &m),
            (Incoming::HookCallback { request_id, .. }, Answer::Continue) => outgoing::hook_continue(request_id),
            (Incoming::HookCallback { request_id, input, .. }, Answer::HookAllow(m))
                if outgoing::is_pre_tool_use(input) =>
            {
                outgoing::hook_allow(request_id, &m)
            }
            (Incoming::HookCallback { request_id, input, .. }, Answer::HookDeny(m))
                if outgoing::is_pre_tool_use(input) =>
            {
                outgoing::hook_deny(request_id, &m)
            }
            (Incoming::McpMessage { request_id, .. }, Answer::Mcp(v)) => outgoing::mcp_response(request_id, &v),
            _ => return Err(SessionError::Mismatch),
        };
        Ok(self.process.send(&line).await?)
    }

    /// Send a user message: starts a turn.
    pub async fn send_user_message(&mut self, text: &str) -> Result<(), ProcessError> {
        self.process.send(&outgoing::user_message(text)).await
    }

    /// Ask Claude Code to stop the current turn; every interrupt gets its own id (`initialize` is `bm-0`).
    pub async fn interrupt(&mut self) -> Result<(), ProcessError> {
        let id = format!("bm-{}", self.next_id);
        self.next_id += 1;
        self.process.send(&outgoing::interrupt(&id)).await
    }

    /// Kill the process.
    pub async fn close(self) -> Result<(), ProcessError> {
        self.process.close().await
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::time::Duration;
    use tokio::time::timeout;

    /// A stand-in that sends one `mcp_message` after `initialize` and echoes the answer.
    const SERVING: &str = r#"read -r line
        echo '{"type":"control_request","request_id":"q3","request":{"subtype":"mcp_message","server_name":"kapel","message":{"id":0}}}'
        read -r line && printf '{"type":"echo","got":%s}\n' "$line""#;

    #[tokio::test]
    async fn the_rule_answers_an_mcp_message_and_only_mcp_fits_it() -> Result<(), Box<dyn std::error::Error>> {
        let reply = json!({"jsonrpc":"2.0","id":0,"result":{}});
        let answer = Answer::Mcp(reply.clone());
        let rule: Rule = Box::new(move |r| matches!(r, Incoming::McpMessage { .. }).then(|| answer.clone()));
        let args = ["-c".into(), SERVING.into()];
        let mut s = Session::start("sh", &args, &[], &[], rule).await?;
        let limit = Duration::from_secs(5);
        let asked = timeout(limit, s.next()).await?.ok_or("closed")??;
        assert!(matches!(&asked, Incoming::McpMessage { server_name, .. } if server_name == "kapel"));
        let echo = timeout(limit, s.next()).await?.ok_or("closed")??;
        let want: Value = serde_json::from_str(&outgoing::mcp_response("q3", &reply))?;
        assert!(matches!(&echo, Incoming::Other(v) if v["got"] == want));
        let wrong = s.answer(&asked, Answer::Allow).await;
        assert!(matches!(wrong, Err(SessionError::Mismatch)));
        let wrong = s.answer(&echo, Answer::Mcp(reply)).await;
        assert!(matches!(wrong, Err(SessionError::Mismatch)));
        s.close().await?;
        Ok(())
    }

    #[tokio::test]
    async fn start_in_a_missing_folder_is_an_error() {
        let missing = std::env::temp_dir().join(format!("kapel-claude-missing-{}", std::process::id()));
        let rule: Rule = Box::new(|_| None);
        let started = Session::start_in("sh", &[], &[], &[], rule, Some(&missing)).await;
        assert!(matches!(started, Err(ProcessError::Io(_))));
    }
}
