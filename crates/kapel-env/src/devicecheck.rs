//! Version check of a device before work is given out (R-083).

use serde_json::{Value, json};

use crate::package::Version;

/// What a device reports; the id is an opaque label, `None` means unknown or not installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceReport {
    pub device: String,
    pub version: Option<Version>,
}

/// Why work is withheld.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockReason {
    PackageVersion { expected: Version, found: Option<Version> },
}

/// Whether work may be given to the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    Allowed,
    Blocked { reason: BlockReason },
}

/// Mirrors the journal event fields; the caller converts it.
#[derive(Debug, Clone, PartialEq)]
pub struct EnvEvent {
    pub kind: String,
    pub device: String,
    pub package_version: Option<String>,
    pub data: Value,
}

/// The device must match the project exactly: lower, higher or unknown is blocked.
pub fn check_device(expected: Version, report: &DeviceReport) -> Gate {
    if report.version == Some(expected) {
        return Gate::Allowed;
    }
    Gate::Blocked {
        reason: BlockReason::PackageVersion {
            expected,
            found: report.version,
        },
    }
}

/// The event for a block; `None` when allowed.
pub fn gate_event(gate: &Gate, device: &str) -> Option<EnvEvent> {
    match gate {
        Gate::Allowed => None,
        Gate::Blocked { reason } => match reason {
            BlockReason::PackageVersion { expected, found } => Some(EnvEvent {
                kind: "unit_withheld".into(),
                device: device.into(),
                package_version: found.map(|v| v.0.to_string()),
                data: json!({ "reason": "package version", "expected": expected.0 }),
            }),
        },
    }
}

/// A missing tool is reported, never a reason to withhold work; `None` for an empty list.
pub fn tool_event(device: &str, missing: &[String]) -> Option<EnvEvent> {
    if missing.is_empty() {
        return None;
    }
    Some(EnvEvent {
        kind: "tool_missing".into(),
        device: device.into(),
        package_version: None,
        data: json!({ "tools": missing }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(v: Option<u32>) -> DeviceReport {
        DeviceReport {
            device: "dev-a".into(),
            version: v.map(Version),
        }
    }

    #[test]
    fn lower_is_blocked_then_allowed_after_update() {
        let gate = check_device(Version(3), &report(Some(2)));
        let ev = gate_event(&gate, "dev-a");
        assert!(matches!(gate, Gate::Blocked { .. }));
        assert_eq!(
            ev.as_ref().map(|e| e.data["reason"].clone()),
            Some(json!("package version"))
        );
        assert_eq!(ev.and_then(|e| e.package_version), Some("2".to_string()));
        let gate = check_device(Version(3), &report(Some(3)));
        assert_eq!(gate, Gate::Allowed);
        assert_eq!(gate_event(&gate, "dev-a"), None);
    }

    #[test]
    fn unknown_and_higher_are_blocked() {
        for v in [None, Some(4)] {
            assert!(matches!(check_device(Version(3), &report(v)), Gate::Blocked { .. }));
        }
    }

    #[test]
    fn event_keeps_label_and_has_no_hosts() {
        let gate = check_device(Version(3), &report(None));
        let ev = gate_event(&gate, "dev-a");
        assert_eq!(ev.as_ref().map(|e| e.kind.as_str()), Some("unit_withheld"));
        assert_eq!(ev.as_ref().map(|e| e.device.as_str()), Some("dev-a"));
        let text = ev.map(|e| e.data.to_string()).unwrap_or_default();
        assert!(!text.contains('@') && !text.contains("://"));
    }

    #[test]
    fn missing_tool_event_names_tools() {
        let tools = vec!["git".to_string(), "rg".to_string()];
        let ev = tool_event("dev-a", &tools);
        assert_eq!(ev.as_ref().map(|e| e.kind.as_str()), Some("tool_missing"));
        assert_eq!(ev.as_ref().map(|e| e.device.as_str()), Some("dev-a"));
        assert_eq!(ev.map(|e| e.data), Some(json!({ "tools": ["git", "rg"] })));
        assert_eq!(tool_event("dev-a", &[]), None);
    }

    #[test]
    fn missing_tool_does_not_withhold_work() {
        let tools = vec!["git".to_string()];
        assert!(tool_event("dev-a", &tools).is_some());
        let gate = check_device(Version(3), &report(Some(3)));
        assert_eq!(gate, Gate::Allowed);
        assert_eq!(gate_event(&gate, "dev-a"), None);
    }
}
