//! Closed list of the nine kinds of inbox items that need the owner (R-017).

use serde::{Deserialize, Serialize};

/// Kind of an inbox item; closed list. Unknown JSON values are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxKind {
    /// Question on the owner's view, including an unclear view (R-019).
    ViewQuestion,
    /// A version waits for "yes".
    VersionRelease,
    /// Loosening a security ban.
    SecurityLoosening,
    /// Permission request of class "security" (R-006).
    SecurityPermission,
    /// Withdraw, override or defer a plan item that carries the owner's view.
    PlanItemChange,
    /// Choice of a technology stack.
    StackChoice,
    /// Question from the center (R-006).
    CenterQuestion,
    /// A device is needed.
    DeviceNeeded,
    /// Message about a rollback.
    RollbackMessage,
}

impl InboxKind {
    /// All kinds, in a fixed order.
    pub fn all() -> [InboxKind; 9] {
        [
            Self::ViewQuestion,
            Self::VersionRelease,
            Self::SecurityLoosening,
            Self::SecurityPermission,
            Self::PlanItemChange,
            Self::StackChoice,
            Self::CenterQuestion,
            Self::DeviceNeeded,
            Self::RollbackMessage,
        ]
    }

    /// Short English label for display; translations live in `locales/`.
    pub fn label(self) -> &'static str {
        match self {
            Self::ViewQuestion => "view question",
            Self::VersionRelease => "version release",
            Self::SecurityLoosening => "security loosening",
            Self::SecurityPermission => "security permission",
            Self::PlanItemChange => "plan item change",
            Self::StackChoice => "stack choice",
            Self::CenterQuestion => "center question",
            Self::DeviceNeeded => "device needed",
            Self::RollbackMessage => "rollback message",
        }
    }

    /// Machine name; equals the serde name.
    pub fn machine_name(self) -> &'static str {
        match self {
            Self::ViewQuestion => "view_question",
            Self::VersionRelease => "version_release",
            Self::SecurityLoosening => "security_loosening",
            Self::SecurityPermission => "security_permission",
            Self::PlanItemChange => "plan_item_change",
            Self::StackChoice => "stack_choice",
            Self::CenterQuestion => "center_question",
            Self::DeviceNeeded => "device_needed",
            Self::RollbackMessage => "rollback_message",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_has_nine_distinct() {
        let set: HashSet<_> = InboxKind::all().into_iter().collect();
        assert_eq!(set.len(), 9);
    }

    #[test]
    fn round_trips_through_json() -> Result<(), serde_json::Error> {
        for kind in InboxKind::all() {
            let text = serde_json::to_string(&kind)?;
            assert_eq!(serde_json::from_str::<InboxKind>(&text)?, kind);
        }
        Ok(())
    }

    #[test]
    fn foreign_value_is_error() {
        assert!(serde_json::from_str::<InboxKind>("\"nonsense\"").is_err());
    }

    #[test]
    fn labels_unique_and_non_empty() {
        let labels: HashSet<_> = InboxKind::all().into_iter().map(InboxKind::label).collect();
        assert_eq!(labels.len(), 9);
        assert!(labels.iter().all(|l| !l.is_empty()));
    }

    #[test]
    fn machine_name_matches_serde() -> Result<(), serde_json::Error> {
        for kind in InboxKind::all() {
            let text = serde_json::to_string(&kind)?;
            assert_eq!(text, format!("\"{}\"", kind.machine_name()));
        }
        Ok(())
    }
}
