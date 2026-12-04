//! Parse turn messages: text, tools, subagents, compaction, limits.

use serde_json::Value;

/// What a turn message carries for the event log (no token usage numbers).
#[derive(Debug, Clone, PartialEq)]
pub enum Turn {
    /// An assistant or user message; `parent_tool_use_id` is set for subagent messages.
    Message {
        role: String,
        text: Vec<String>,
        /// Tool calls as (name, id).
        tool_uses: Vec<(String, String)>,
        /// A short line for each item of `tool_uses`, in the same order; empty when the input has none (R-125).
        tool_lines: Vec<String>,
        parent_tool_use_id: Option<String>,
    },
    CompactBoundary,
    /// Limit event: kind, state, reset time and used share.
    RateLimit {
        kind: String,
        status: String,
        /// Seconds since the Unix epoch; `None` when unknown.
        resets_at: Option<u64>,
        /// Used share of the window in whole percent; `None` when unknown.
        utilization_percent: Option<u32>,
    },
}

fn st(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

const LINE_KEYS: [&str; 7] = [
    "command",
    "file_path",
    "path",
    "pattern",
    "url",
    "description",
    "prompt",
];
const LINE_CHARS: usize = 120;

/// First line of the first non-blank string among the known input keys of a tool call, cut to `LINE_CHARS`.
fn tool_line(block: &Value) -> String {
    let input = block.get("input");
    let mut values = LINE_KEYS.iter().filter_map(|k| input?.get(k)?.as_str());
    let value = values.find(|s| !s.trim().is_empty()).unwrap_or_default();
    value
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(LINE_CHARS)
        .collect()
}

/// Recognise a turn message; `None` for any other line.
pub fn parse_turn(v: &Value) -> Option<Turn> {
    match (st(v, "type").as_str(), st(v, "subtype").as_str()) {
        ("system", "compact_boundary") => Some(Turn::CompactBoundary),
        ("rate_limit_event", _) => {
            let info = v.get("rate_limit_info")?;
            Some(Turn::RateLimit {
                kind: st(info, "rateLimitType"),
                status: st(info, "status"),
                resets_at: crate::limit::reset_time(info),
                utilization_percent: crate::limit::utilization_percent(info),
            })
        }
        (role @ ("assistant" | "user"), _) => {
            let blocks = v.pointer("/message/content").and_then(Value::as_array);
            let (mut text, mut tool_uses, mut tool_lines) = (vec![], vec![], vec![]);
            for b in blocks.into_iter().flatten() {
                match st(b, "type").as_str() {
                    "text" => text.push(st(b, "text")),
                    "tool_use" => {
                        tool_uses.push((st(b, "name"), st(b, "id")));
                        tool_lines.push(tool_line(b));
                    }
                    _ => {}
                }
            }
            let parent_tool_use_id = v.get("parent_tool_use_id").and_then(Value::as_str).map(String::from);
            Some(Turn::Message {
                role: role.into(),
                text,
                tool_uses,
                tool_lines,
                parent_tool_use_id,
            })
        }
        _ => None,
    }
}
