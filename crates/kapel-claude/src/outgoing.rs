//! Outgoing stream lines: user message, control_request, control_response.

use serde_json::{Value, json};

/// A hook registration for `initialize`: event, matcher pattern and callback ids.
#[derive(Debug, Clone, PartialEq)]
pub struct HookSpec {
    pub event: String,
    pub matcher: String,
    pub callback_ids: Vec<String>,
}

fn line(v: Value) -> String {
    v.to_string()
}

/// A user text message.
pub fn user_message(text: &str) -> String {
    line(json!({"type":"user","message":{"role":"user","content":text}}))
}

fn control_request(request_id: &str, request: Value) -> String {
    line(json!({"type":"control_request","request_id":request_id,"request":request}))
}

/// `initialize` request; the `hooks` object is sent only when hooks are given.
pub fn initialize(request_id: &str, hooks: &[HookSpec]) -> String {
    let mut req = json!({"subtype":"initialize"});
    if !hooks.is_empty() {
        let mut map = serde_json::Map::new();
        for h in hooks {
            let entry = json!({"matcher":h.matcher,"hookCallbackIds":h.callback_ids});
            map.entry(h.event.clone())
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .into_iter()
                .for_each(|a| a.push(entry.clone()));
        }
        req["hooks"] = Value::Object(map);
    }
    control_request(request_id, req)
}

/// `interrupt` request.
pub fn interrupt(request_id: &str) -> String {
    control_request(request_id, json!({"subtype":"interrupt"}))
}

fn control_response(request_id: &str, body: Value) -> String {
    line(json!({"type":"control_response","response":{
        "subtype":"success","request_id":request_id,"response":body}}))
}

/// Answer to `can_use_tool`: allow with the original input.
pub fn allow_tool(request_id: &str, input: &Value) -> String {
    control_response(request_id, json!({"behavior":"allow","updatedInput":input}))
}

/// Answer to `can_use_tool`: deny with a reason.
pub fn deny_tool(request_id: &str, message: &str) -> String {
    control_response(request_id, json!({"behavior":"deny","message":message}))
}

/// Answer to `hook_callback`: let the tool call continue.
pub fn hook_continue(request_id: &str) -> String {
    control_response(request_id, json!({"continue":true}))
}

/// Answer to `mcp_message`: the JSON-RPC reply of the in-program tool server.
pub fn mcp_response(request_id: &str, value: &Value) -> String {
    control_response(request_id, json!({"mcp_response":value}))
}

const PRE_TOOL_USE: &str = "PreToolUse";

/// True when a `hook_callback` input is of the `PreToolUse` event, the only one a hook decision answers.
pub fn is_pre_tool_use(input: &Value) -> bool {
    input.get("hook_event_name").and_then(Value::as_str) == Some(PRE_TOOL_USE)
}

// With `is_pre_tool_use`, the only place holding the Claude Code names of a hook decision.
fn hook_decision(request_id: &str, decision: &str, reason: &str) -> String {
    control_response(
        request_id,
        json!({"hookSpecificOutput":{
            "hookEventName":PRE_TOOL_USE,
            "permissionDecision":decision,
            "permissionDecisionReason":reason}}),
    )
}

/// Answer to a `PreToolUse` `hook_callback`: allow the tool call, with a reason.
///
/// The shape follows the Claude Code hook output format. The allow answer is not
/// verified by a live run (see "Not verified" in `docs/claude-code-stream.md`):
/// an allow from a hook may let the call run without a `can_use_tool` request.
pub fn hook_allow(request_id: &str, reason: &str) -> String {
    hook_decision(request_id, "allow", reason)
}

/// Answer to a `PreToolUse` `hook_callback`: deny the tool call, with a reason.
///
/// The shape is verified by a live run (`docs/claude-code-stream.md`, section
/// "Hooks"): a deny stops the call before any permission request, also a
/// pre-approved write and a shell command.
pub fn hook_deny(request_id: &str, reason: &str) -> String {
    hook_decision(request_id, "deny", reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(s: String, expected: Value) {
        assert_eq!(serde_json::from_str::<Value>(&s).ok(), Some(expected));
    }

    #[test]
    fn user_line() {
        same(
            user_message("hi"),
            json!({"type":"user","message":{"role":"user","content":"hi"}}),
        );
    }

    #[test]
    fn initialize_with_and_without_hooks() {
        same(
            initialize("r1", &[]),
            json!({"type":"control_request","request_id":"r1","request":{"subtype":"initialize"}}),
        );
        let hooks = [HookSpec {
            event: "PreToolUse".into(),
            matcher: "Bash".into(),
            callback_ids: vec!["hook_0".into()],
        }];
        same(
            initialize("r2", &hooks),
            json!({"type":"control_request","request_id":"r2","request":{"subtype":"initialize",
            "hooks":{"PreToolUse":[{"matcher":"Bash","hookCallbackIds":["hook_0"]}]}}}),
        );
    }

    #[test]
    fn interrupt_line() {
        same(
            interrupt("r3"),
            json!({"type":"control_request","request_id":"r3","request":{"subtype":"interrupt"}}),
        );
    }

    #[test]
    fn responses() {
        let ok = |body| {
            json!({"type":"control_response","response":{
            "subtype":"success","request_id":"q","response":body}})
        };
        let input = json!({"command":"ls"});
        same(
            allow_tool("q", &input),
            ok(json!({"behavior":"allow","updatedInput":{"command":"ls"}})),
        );
        same(deny_tool("q", "no"), ok(json!({"behavior":"deny","message":"no"})));
        same(hook_continue("q"), ok(json!({"continue":true})));
    }

    #[test]
    fn mcp_response_line() {
        let reply = json!({"jsonrpc":"2.0","id":1,"result":{"tools":[]}});
        same(
            mcp_response("q3", &reply),
            json!({"type":"control_response","response":{
                "subtype":"success","request_id":"q3","response":{"mcp_response":reply}}}),
        );
    }

    #[test]
    fn only_the_pre_tool_use_event_is_pre_tool_use() {
        assert!(is_pre_tool_use(&json!({"hook_event_name":"PreToolUse"})));
        for other in [
            json!({}),
            Value::Null,
            json!({"hook_event_name":1}),
            json!({"hook_event_name":"PostToolUse"}),
        ] {
            assert!(!is_pre_tool_use(&other), "{other}");
        }
    }

    #[test]
    fn hook_decision_lines() {
        assert_eq!(
            hook_allow("q", "in scope"),
            concat!(
                r#"{"response":{"request_id":"q","response":{"hookSpecificOutput":{"#,
                r#""hookEventName":"PreToolUse","permissionDecision":"allow","#,
                r#""permissionDecisionReason":"in scope"}},"subtype":"success"},"#,
                r#""type":"control_response"}"#
            )
        );
        assert_eq!(
            hook_deny("q", "not \"here\"\nstop"),
            concat!(
                r#"{"response":{"request_id":"q","response":{"hookSpecificOutput":{"#,
                r#""hookEventName":"PreToolUse","permissionDecision":"deny","#,
                r#""permissionDecisionReason":"not \"here\"\nstop"}},"subtype":"success"},"#,
                r#""type":"control_response"}"#
            )
        );
    }
}
