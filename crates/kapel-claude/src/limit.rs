//! Rate limit readings: reset time, used share and whether a rejection is still in force (R-039).

use serde_json::Value;

/// Reset time in whole seconds since the Unix epoch.
///
/// `info` is the `rate_limit_info` object of a `rate_limit_event` line. Only its own
/// `resetsAt` counts. `None` means unknown: the key is absent or its value is not a
/// non-negative whole number.
pub fn reset_time(info: &Value) -> Option<u64> {
    info.get("resetsAt").and_then(Value::as_u64)
}

/// Used share of the window in whole percent, rounded down.
///
/// The largest of the fractions in `utilization` of `info` itself and of each of its
/// `unifiedWindows`. `None` when none of them is a non-negative number.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is not negative and a float cast saturates at u32::MAX"
)]
pub fn utilization_percent(info: &Value) -> Option<u32> {
    let windows = info.get("unifiedWindows").and_then(Value::as_object);
    std::iter::once(info)
        .chain(windows.into_iter().flat_map(|w| w.values()))
        .filter_map(|v| v.get("utilization").and_then(Value::as_f64))
        .filter(|fraction| *fraction >= 0.0)
        .reduce(f64::max)
        // The margin keeps 0.29 at 29: in binary it times 100 is just under 29.
        .map(|fraction| (fraction * 100.0 + 1e-9).floor() as u32)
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
    use super::{rejection_in_force, reset_time, utilization_percent};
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
    fn utilization_is_read_from_both_sample_shapes() {
        assert_eq!(utilization_percent(&info(WITH_RESET)), Some(11));
        let top = json!({"status": "allowed_warning", "utilization": 0.98});
        assert_eq!(utilization_percent(&top), Some(98));
    }

    #[test]
    fn the_largest_utilization_counts_rounded_down() {
        let both =
            json!({"utilization": 0.29, "unifiedWindows": {"a": {"utilization": 0.1}, "b": {"utilization": "x"}}});
        assert_eq!(utilization_percent(&both), Some(29));
        let window =
            json!({"utilization": 0.2, "unifiedWindows": {"a": {"utilization": 0.999}, "b": {"utilization": 0.5}}});
        assert_eq!(utilization_percent(&window), Some(99));
        assert_eq!(utilization_percent(&json!({"utilization": 1.25})), Some(125));
    }

    #[test]
    fn absent_or_bad_utilization_is_unknown() {
        assert_eq!(utilization_percent(&json!({})), None);
        assert_eq!(utilization_percent(&json!({"unifiedWindows": {"a": {}}})), None);
        for bad in [json!(null), json!("0.5"), json!(-0.1)] {
            assert_eq!(utilization_percent(&json!({ "utilization": bad })), None, "{bad}");
            let window = json!({"unifiedWindows": {"a": {"utilization": bad}}});
            assert_eq!(utilization_percent(&window), None, "{bad}");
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
