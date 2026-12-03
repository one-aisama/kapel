//! Token use and context of a turn, read from a result line (R-105, R-126).

use serde_json::Value;

/// Token numbers of one result line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenUse {
    /// Tokens of the whole turn: the sum of the four fields of `usage`.
    pub tokens: u64,
    /// The same sum for the last model call; `None` when the line lists no iterations.
    pub context_used: Option<u64>,
    /// Largest `contextWindow` of `modelUsage`; `None` when no model names one.
    pub context_window: Option<u64>,
}

const FIELDS: [&str; 4] = [
    "input_tokens",
    "output_tokens",
    "cache_creation_input_tokens",
    "cache_read_input_tokens",
];

fn sum(usage: &Value) -> u64 {
    FIELDS
        .iter()
        .filter_map(|key| usage.get(key).and_then(Value::as_u64))
        .fold(0, u64::saturating_add)
}

/// Token use of a result line; `None` when the line has no `usage` object.
pub(crate) fn parse_usage(line: &Value) -> Option<TokenUse> {
    let usage = line.get("usage").filter(|u| u.is_object())?;
    let context_used = usage
        .get("iterations")
        .and_then(Value::as_array)
        .and_then(|calls| calls.last())
        .filter(|call| call.is_object())
        .map(sum);
    let context_window = line.get("modelUsage").and_then(Value::as_object).and_then(|models| {
        models
            .values()
            .filter_map(|model| model.get("contextWindow").and_then(Value::as_u64))
            .max()
    });
    Some(TokenUse {
        tokens: sum(usage),
        context_used,
        context_window,
    })
}
