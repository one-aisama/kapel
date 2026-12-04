//! Test: parsing of recorded sample lines of the stream.

use kapel_claude::{Incoming, TokenUse, Turn, parse_line};
use serde_json::{Value, json};

fn sample(n: usize) -> Incoming {
    let line = include_str!("samples.jsonl").lines().nth(n).unwrap_or("");
    parse_line(line).unwrap_or(Incoming::Other(Value::Null))
}

#[test]
fn init_and_result() {
    let caps = vec!["interrupt_receipt_v1".to_string(), "msg_lifecycle_v1".to_string()];
    let init = Incoming::Init {
        session_id: "c5d8984c".into(),
        model: "claude-haiku-5-5".into(),
        capabilities: caps,
        version: String::new(),
    };
    assert_eq!(sample(0), init);
    let ok = Incoming::Result {
        subtype: "success".into(),
        is_error: false,
        session_id: "c5d8984c".into(),
        text: "DONE".into(),
        usage: None,
    };
    assert_eq!(sample(1), ok);
    let bad = Incoming::Result {
        subtype: "error_during_execution".into(),
        is_error: true,
        session_id: "c5d8984c".into(),
        text: String::new(),
        usage: None,
    };
    assert_eq!(sample(5), bad);
}

#[test]
fn init_carries_the_claude_code_version_when_present() {
    let line = json!({"type": "system", "subtype": "init", "claude_code_version": "1.2.3"}).to_string();
    assert!(matches!(parse_line(&line), Ok(Incoming::Init { version, .. }) if version == "1.2.3"));
    let line = json!({"type": "system", "subtype": "init"}).to_string();
    assert!(matches!(parse_line(&line), Ok(Incoming::Init { version, .. }) if version.is_empty()));
}

#[test]
fn result_text_keeps_its_lines() {
    assert!(matches!(sample(12), Incoming::Result { text, .. } if text == "Verdict: pass\n\nNo findings."));
}

fn usage_of(line: Value) -> Option<TokenUse> {
    match parse_line(&line.to_string()) {
        Ok(Incoming::Result { usage, .. }) => usage,
        // Matches no expected value below, so a line that is not a result fails its test.
        _ => Some(TokenUse {
            tokens: u64::MAX,
            context_used: None,
            context_window: None,
        }),
    }
}

#[test]
fn result_usage_gives_tokens_and_context() {
    let line = json!({
        "type": "result",
        "subtype": "success",
        "usage": {
            "input_tokens": 10,
            "output_tokens": 20,
            "cache_creation_input_tokens": 300,
            "cache_read_input_tokens": 4000,
            "iterations": [
                {"input_tokens": 9, "output_tokens": 9},
                {
                    "input_tokens": 1,
                    "output_tokens": 2,
                    "cache_creation_input_tokens": 30,
                    "cache_read_input_tokens": 400
                }
            ]
        },
        "modelUsage": {
            "model-a": {"contextWindow": 200000},
            "model-b": {"contextWindow": 1000000},
            "model-c": {}
        }
    });
    let want = TokenUse {
        tokens: 4330,
        context_used: Some(433),
        context_window: Some(1_000_000),
    };
    assert_eq!(usage_of(line), Some(want));
}

#[test]
fn result_without_usage_or_its_parts() {
    assert_eq!(usage_of(json!({"type": "result", "subtype": "success"})), None);
    let line = json!({"type": "result", "usage": null, "modelUsage": {"model-a": {"contextWindow": 5}}});
    assert_eq!(usage_of(line), None);
    let line = json!({"type": "result", "usage": {"input_tokens": 7, "iterations": []}});
    let want = TokenUse {
        tokens: 7,
        context_used: None,
        context_window: None,
    };
    assert_eq!(usage_of(line), Some(want));
}

#[test]
fn control_requests() {
    let tool = Incoming::CanUseTool {
        request_id: "eb7d9bb4".into(),
        tool_name: "Bash".into(),
        input: json!({"command": "hostname > host1.txt"}),
    };
    assert_eq!(sample(2), tool);
    let input = json!({"tool_name": "Bash", "hook_event_name": "PreToolUse"});
    let hook = Incoming::HookCallback {
        request_id: "a013a354".into(),
        callback_id: "hook_0".into(),
        input,
    };
    assert_eq!(sample(3), hook);
}

#[test]
fn other_and_bad_json() {
    assert!(matches!(sample(4), Incoming::Turn(Turn::Message { role, .. }) if role == "user"));
    assert!(matches!(sample(11), Incoming::Other(v) if v["type"] == "system"));
    assert!(parse_line("not json").is_err());
}

fn turn(n: usize) -> Turn {
    match sample(n) {
        Incoming::Turn(t) => t,
        // Matches no expected value below, so a sample that is not a turn fails its test.
        _ => Turn::RateLimit {
            kind: "not a turn".into(),
            status: n.to_string(),
            resets_at: None,
            utilization_percent: None,
        },
    }
}

#[test]
fn messages_text_tools_subagent() {
    let want = Turn::Message {
        role: "assistant".into(),
        text: vec!["DONE".into()],
        tool_uses: vec![("Bash".into(), "toolu_01".into())],
        tool_lines: vec![String::new()],
        parent_tool_use_id: None,
    };
    assert_eq!(turn(6), want);
    assert!(matches!(turn(7), Turn::Message { parent_tool_use_id: Some(p), .. } if p == "toolu_01"));
    assert!(matches!(turn(8), Turn::Message { role, text, .. } if role == "user" && text.is_empty()));
}

fn lines_of(content: Value) -> Vec<String> {
    let line = json!({"type": "assistant", "message": {"content": content}});
    match parse_line(&line.to_string()) {
        Ok(Incoming::Turn(Turn::Message { tool_lines, .. })) => tool_lines,
        // Matches no expected value below, so a line that is not a message fails its test.
        _ => vec!["not a message".into()],
    }
}

#[test]
fn tool_calls_give_short_lines() {
    let content = json!([
        {"type": "tool_use", "name": "Bash", "id": "t1", "input": {"description": "d", "command": "ls -l\necho x"}},
        {"type": "tool_use", "name": "Read", "id": "t2", "input": {"command": "  ", "file_path": "src/a.rs"}},
        {"type": "tool_use", "name": "Other", "id": "t3", "input": {"limit": 5}}
    ]);
    assert_eq!(lines_of(content), ["ls -l", "src/a.rs", ""]);
}

#[test]
fn long_tool_line_is_cut_on_a_char_boundary() {
    let content = json!([{"type": "tool_use", "name": "Task", "id": "t1", "input": {"prompt": "é".repeat(121)}}]);
    assert_eq!(lines_of(content), ["é".repeat(120)]);
}

#[test]
fn compaction_and_limits() {
    assert_eq!(sample(9), Incoming::Turn(Turn::CompactBoundary));
    let limit = Turn::RateLimit {
        kind: "seven_day".into(),
        status: "allowed".into(),
        resets_at: None,
        utilization_percent: Some(11),
    };
    assert_eq!(turn(10), limit);
    let warning = Turn::RateLimit {
        kind: "seven_day".into(),
        status: "allowed_warning".into(),
        resets_at: Some(1_796_158_800),
        utilization_percent: Some(98),
    };
    assert_eq!(turn(13), warning);
}
