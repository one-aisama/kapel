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
            let (mut text, mut tool_uses) = (vec![], vec![]);
            for b in blocks.into_iter().flatten() {
                match st(b, "type").as_str() {
                    "text" => text.push(st(b, "text")),
                    "tool_use" => tool_uses.push((st(b, "name"), st(b, "id"))),
                    _ => {}
                }
            }
            let parent_tool_use_id = v.get("parent_tool_use_id").and_then(Value::as_str).map(String::from);
            Some(Turn::Message {
                role: role.into(),
                text,
                tool_uses,
                parent_tool_use_id,
            })
        }
        _ => None,
    }
}
