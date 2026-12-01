//! Rate limit readings: the reset time and whether a rejection is still in force (R-039).

use serde_json::Value;

/// Reset time in whole seconds since the Unix epoch.
///
/// `info` is the `rate_limit_info` object of a `rate_limit_event` line. Only its own
/// `resetsAt` counts. `None` means unknown: the key is absent or its value is not a
/// non-negative whole number.
pub fn reset_time(info: &Value) -> Option<u64> {
    info.get("resetsAt").and_then(Value::as_u64)
}

/// Whether a rejection is still in force at `now_secs`.
///
/// Both `resets_at` and `now_secs` are seconds since the Unix epoch. True only for the
/// status `rejected` before the reset; with an unknown reset time it stays in force.
/// At the reset second and later it is over.
pub fn rejection_in_force(status: &str, resets_at: Option<u64>, now_secs: u64) -> bool {
    status == "rejected" && resets_at.is_none_or(|reset| now_secs < reset)
}

#[cfg(test)]
mod tests {
    use super::{rejection_in_force, reset_time};
    use serde_json::{Value, json};

    const WITH_RESET: &str = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":1796504400,"rateLimitType":"seven_day","overageStatus":"rejected","overageDisabledReason":"org_level_disabled","isUsingOverage":false,"unifiedWindows":{"seven_day":{"utilization":0.11,"resetsAt":1796504400,"status":"allowed"}}}}"#;
    const WINDOW_RESET_ONLY: &str = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"seven_day","unifiedWindows":{"seven_day":{"utilization":0.11,"resetsAt":1796504400}}}}"#;

    fn info(line: &str) -> Value {
        let parsed: Value = serde_json::from_str(line).unwrap_or_default();
        let found = parsed.pointer("/rate_limit_info").cloned();
        assert!(found.is_some(), "no rate_limit_info in {line}");
        found.unwrap_or_default()
    }

    #[test]
    fn recorded_line_gives_reset_and_no_rejection() {
        let info = info(WITH_RESET);
        let reset = reset_time(&info);
        assert_eq!(reset, Some(1_796_504_400));
        let status = info["status"].as_str().unwrap_or_default();
        assert_eq!(status, "allowed");
        assert!(!rejection_in_force(status, reset, 1_796_504_399));
    }

    #[test]
    fn only_the_top_level_reset_counts() {
        assert_eq!(reset_time(&info(WINDOW_RESET_ONLY)), None);
    }

    #[test]
    fn bad_value_forms_are_unknown() {
        assert_eq!(reset_time(&json!({})), None);
        for bad in [json!(null), json!("1796504400"), json!(-1), json!(1.5)] {
            assert_eq!(reset_time(&json!({ "resetsAt": bad })), None, "{bad}");
        }
    }

    #[test]
    fn rejection_holds_until_the_reset_second() {
        assert!(rejection_in_force("rejected", Some(100), 99));
        assert!(!rejection_in_force("rejected", Some(100), 100));
        assert!(!rejection_in_force("rejected", Some(100), 101));
        assert!(rejection_in_force("rejected", None, 101));
    }

    #[test]
    fn allowed_statuses_are_never_a_rejection() {
        for status in ["allowed", "allowed_warning"] {
            assert!(!rejection_in_force(status, Some(100), 99), "{status}");
            assert!(!rejection_in_force(status, None, 99), "{status}");
        }
    }
}
