//! Parse one line of the Claude Code stream: init, result, control requests, other.

use serde_json::Value;

use crate::tokens::TokenUse;

/// One parsed line of the Claude Code stream.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Init {
        session_id: String,
        model: String,
        capabilities: Vec<String>,
        /// The `claude_code_version` of the line; empty when the key is absent.
        version: String,
    },
    Result {
        subtype: String,
        is_error: bool,
        session_id: String,
        /// Final text of the turn; empty when the line has none (error results).
        text: String,
        /// Token use of the turn; `None` when the line has no `usage` object.
        usage: Option<TokenUse>,
    },
    CanUseTool {
        request_id: String,
        tool_name: String,
        input: Value,
    },
    HookCallback {
        request_id: String,
        callback_id: String,
        input: Value,
    },
    /// A JSON-RPC message of the CLI to a tool server that lives inside the program.
    McpMessage {
        request_id: String,
        server_name: String,
        message: Value,
    },
    /// Assistant/user message, compaction or limit event.
    Turn(crate::turn::Turn),
    /// Any other valid JSON line, kept as is.
    Other(Value),
}

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("line is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
}

fn s(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn j(v: &Value, key: &str) -> Value {
    v.get(key).cloned().unwrap_or(Value::Null)
}

/// Parse one stream line; unknown message kinds become `Incoming::Other`.
pub fn parse_line(line: &str) -> Result<Incoming, ParseError> {
    let v: Value = serde_json::from_str(line)?;
    let req = j(&v, "request");
    let caps = |c: &Value| {
        c.as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
    };
    Ok(
        match (
            s(&v, "type").as_str(),
            s(&v, "subtype").as_str(),
            s(&req, "subtype").as_str(),
        ) {
            ("system", "init", _) => Incoming::Init {
                session_id: s(&v, "session_id"),
                model: s(&v, "model"),
                capabilities: caps(&j(&v, "capabilities")).unwrap_or_default(),
                version: s(&v, "claude_code_version"),
            },
            ("result", sub, _) => Incoming::Result {
                subtype: sub.into(),
                is_error: v.get("is_error").and_then(Value::as_bool).unwrap_or(false),
                session_id: s(&v, "session_id"),
                text: s(&v, "result"),
                usage: crate::tokens::parse_usage(&v),
            },
            ("control_request", _, "can_use_tool") => Incoming::CanUseTool {
                request_id: s(&v, "request_id"),
                tool_name: s(&req, "tool_name"),
                input: j(&req, "input"),
            },
            ("control_request", _, "hook_callback") => Incoming::HookCallback {
                request_id: s(&v, "request_id"),
                callback_id: s(&req, "callback_id"),
                input: j(&req, "input"),
            },
            ("control_request", _, "mcp_message") => Incoming::McpMessage {
                request_id: s(&v, "request_id"),
                server_name: s(&req, "server_name"),
                message: j(&req, "message"),
            },
            _ => match crate::turn::parse_turn(&v) {
                Some(t) => Incoming::Turn(t),
                None => Incoming::Other(v),
            },
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mcp_message_request() {
        let message = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
        let line = json!({"type":"control_request","request_id":"q3",
            "request":{"subtype":"mcp_message","server_name":"kapel","message":message}});
        let want = Incoming::McpMessage {
            request_id: "q3".into(),
            server_name: "kapel".into(),
            message,
        };
        assert_eq!(parse_line(&line.to_string()).ok(), Some(want));
    }
}
