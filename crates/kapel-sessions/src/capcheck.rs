//! Start check of a session: pinned version and required capabilities per device (R-008).

use crate::record::SessionRecord;
use crate::stream::{NewEvent, new_event};
use kapel_claude::capabilities::missing;
use serde_json::json;

/// Config data of one device: the pinned CLI version and the capabilities a session needs.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceCaps {
    pub device: String,
    pub pinned_version: String,
    pub required: Vec<String>,
}

/// Why a session start is rejected; the missing list is kept even when the version reason wins.
#[derive(Debug, Clone, PartialEq)]
pub enum RejectReason {
    VersionMismatch {
        pinned: String,
        seen: String,
        missing: Vec<String>,
    },
    MissingCapabilities(Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum StartCheck {
    Ok,
    Rejected { reason: RejectReason },
}

/// Exact version equality with the pin, then the required capabilities.
pub fn check_start(caps: &DeviceCaps, seen_version: &str, have: &[String]) -> StartCheck {
    let missing = missing(&caps.required, have);
    let reason = if seen_version != caps.pinned_version {
        RejectReason::VersionMismatch {
            pinned: caps.pinned_version.clone(),
            seen: seen_version.into(),
            missing,
        }
    } else if !missing.is_empty() {
        RejectReason::MissingCapabilities(missing)
    } else {
        return StartCheck::Ok;
    };
    StartCheck::Rejected { reason }
}

/// The journal event of a rejected start (R-008).
pub fn rejected_event(rec: &SessionRecord, project: &str, reason: &RejectReason) -> NewEvent {
    let data = match reason {
        RejectReason::VersionMismatch { pinned, seen, missing } => {
            json!({"reason": "version_mismatch", "pinned": pinned, "seen": seen, "missing": missing})
        }
        RejectReason::MissingCapabilities(m) => json!({"reason": "missing_capabilities", "missing": m}),
    };
    new_event(rec, project, "session_start_rejected", data)
}

/// The capability config of one device, if known.
pub fn required_for<'a>(devices: &'a [DeviceCaps], device: &str) -> Option<&'a DeviceCaps> {
    devices.iter().find(|d| d.device == device)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }
    fn caps() -> DeviceCaps {
        DeviceCaps {
            device: "device-a".into(),
            pinned_version: "2.1".into(),
            required: v(&["a", "b", "c"]),
        }
    }
    fn rejected(r: StartCheck) -> Option<RejectReason> {
        let StartCheck::Rejected { reason } = r else {
            return None;
        };
        Some(reason)
    }

    #[test]
    fn pinned_version_and_all_capabilities_pass() {
        assert_eq!(check_start(&caps(), "2.1", &v(&["c", "b", "a", "x"])), StartCheck::Ok);
    }

    #[test]
    fn other_version_is_rejected_even_when_prefix() {
        let want = RejectReason::VersionMismatch {
            pinned: "2.1".into(),
            seen: "2.1.3".into(),
            missing: vec![],
        };
        assert_eq!(
            rejected(check_start(&caps(), "2.1.3", &v(&["a", "b", "c"]))),
            Some(want)
        );
    }

    #[test]
    fn missing_capabilities_follow_required_order() {
        let c = DeviceCaps {
            required: v(&["c", "a", "b"]),
            ..caps()
        };
        let got = rejected(check_start(&c, "2.1", &v(&["b"])));
        assert_eq!(got, Some(RejectReason::MissingCapabilities(v(&["c", "a"]))));
    }

    #[test]
    fn version_reason_wins_and_keeps_missing_list() {
        let got = rejected(check_start(&caps(), "3.0", &v(&["b"])));
        let want = RejectReason::VersionMismatch {
            pinned: "2.1".into(),
            seen: "3.0".into(),
            missing: v(&["a", "c"]),
        };
        assert_eq!(got, Some(want));
    }

    #[test]
    fn registry_finds_known_device_only() {
        let list = vec![caps()];
        assert_eq!(required_for(&list, "device-a"), Some(&list[0]));
        assert_eq!(required_for(&list, "device-b"), None);
    }

    #[test]
    fn rejected_event_carries_session_and_reason() {
        let reason = RejectReason::MissingCapabilities(v(&["a"]));
        let e = rejected_event(&crate::stream::tests::rec(), "proj", &reason);
        assert_eq!(
            (e.kind.as_str(), e.project.as_str()),
            ("session_start_rejected", "proj")
        );
        assert_eq!(e.data["session"], "S-1");
        assert_eq!(e.data["reason"], "missing_capabilities");
        assert_eq!(e.data["missing"], json!(["a"]));
    }

    #[test]
    fn version_mismatch_event_keeps_missing_list() {
        let reason = RejectReason::VersionMismatch {
            pinned: "2.1".into(),
            seen: "3.0".into(),
            missing: v(&["a", "c"]),
        };
        let e = rejected_event(&crate::stream::tests::rec(), "proj", &reason);
        assert_eq!(e.kind, "session_start_rejected");
        for (k, val) in [("reason", "version_mismatch"), ("pinned", "2.1"), ("seen", "3.0")] {
            assert_eq!(e.data[k], val);
        }
        assert_eq!(e.data["session"], "S-1");
        assert_eq!(e.data["missing"], json!(["a", "c"]));
    }
}
