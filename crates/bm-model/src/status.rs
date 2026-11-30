//! Unit and plan item statuses: the closed lists of R-040 with machine names and English labels.

use serde::{Deserialize, Serialize};

/// Unit status; the closed list of R-040. Unknown JSON values are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitStatus {
    InList,
    WaitsSlot,
    WaitsAnswer,
    Running,
    AtGate,
    InMergeQueue,
    Merged,
    RolledBack,
    Done,
    Stuck,
    Dropped,
}

impl UnitStatus {
    /// Short English label for display; translations live in `locales/`.
    pub fn label(self) -> &'static str {
        match self {
            Self::InList => "in list",
            Self::WaitsSlot => "waits for a slot",
            Self::WaitsAnswer => "waits for an answer",
            Self::Running => "running",
            Self::AtGate => "at the gate",
            Self::InMergeQueue => "in merge queue",
            Self::Merged => "merged",
            Self::RolledBack => "rolled back",
            Self::Done => "done",
            Self::Stuck => "stuck",
            Self::Dropped => "dropped",
        }
    }
}

/// Plan item status; the closed list of R-040 for items. Unknown JSON values are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatus {
    Coarse,
    Detailed,
    InProgress,
    Done,
    Dropped,
    Postponed,
}

impl ItemStatus {
    /// Short English label for display; translations live in `locales/`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Coarse => "coarse",
            Self::Detailed => "detailed",
            Self::InProgress => "in progress",
            Self::Done => "done",
            Self::Dropped => "dropped",
            Self::Postponed => "postponed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use UnitStatus as S;
    // (value, machine name, English label)
    const ALL: [(S, &str, &str); 11] = [
        (S::InList, "in_list", "in list"),
        (S::WaitsSlot, "waits_slot", "waits for a slot"),
        (S::WaitsAnswer, "waits_answer", "waits for an answer"),
        (S::Running, "running", "running"),
        (S::AtGate, "at_gate", "at the gate"),
        (S::InMergeQueue, "in_merge_queue", "in merge queue"),
        (S::Merged, "merged", "merged"),
        (S::RolledBack, "rolled_back", "rolled back"),
        (S::Done, "done", "done"),
        (S::Stuck, "stuck", "stuck"),
        (S::Dropped, "dropped", "dropped"),
    ];

    #[test]
    fn roundtrip_every_value() -> Result<(), serde_json::Error> {
        for (s, machine, _) in ALL {
            let json = serde_json::to_string(&s)?;
            assert_eq!(json, format!("\"{}\"", machine));
            assert_eq!(serde_json::from_str::<UnitStatus>(&json)?, s);
        }
        Ok(())
    }

    #[test]
    fn foreign_value_is_error() {
        for bad in ["\"unknown\"", "\"Done\"", "\"\"", "\"finished\"", "5", "null"] {
            assert!(serde_json::from_str::<UnitStatus>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn labels_match_r040() {
        for (s, _, label) in ALL {
            assert_eq!(s.label(), label);
        }
    }

    #[test]
    fn every_value_has_a_russian_translation() -> Result<(), toml::de::Error> {
        for (table, machines) in [
            ("unit_status", ALL.iter().map(|x| x.1).collect::<Vec<_>>()),
            ("item_status", ITEMS.iter().map(|x| x.1).collect::<Vec<_>>()),
        ] {
            let keys = crate::ru_keys(table)?;
            assert_eq!(keys.len(), machines.len(), "{table}");
            for machine in machines {
                assert!(keys.iter().any(|k| k == machine), "{table}.{machine}");
            }
        }
        Ok(())
    }

    const ITEMS: [(ItemStatus, &str, &str); 6] = [
        (ItemStatus::Coarse, "coarse", "coarse"),
        (ItemStatus::Detailed, "detailed", "detailed"),
        (ItemStatus::InProgress, "in_progress", "in progress"),
        (ItemStatus::Done, "done", "done"),
        (ItemStatus::Dropped, "dropped", "dropped"),
        (ItemStatus::Postponed, "postponed", "postponed"),
    ];

    #[test]
    fn item_roundtrip_and_labels() -> Result<(), serde_json::Error> {
        for (s, machine, label) in ITEMS {
            let json = serde_json::to_string(&s)?;
            assert_eq!(json, format!("\"{}\"", machine));
            assert_eq!(serde_json::from_str::<ItemStatus>(&json)?, s);
            assert_eq!(s.label(), label);
        }
        Ok(())
    }

    #[test]
    fn item_foreign_value_is_error() {
        for bad in ["\"unknown\"", "\"Done\"", "\"\"", "\"finished\"", "5", "null"] {
            assert!(serde_json::from_str::<ItemStatus>(bad).is_err(), "{bad}");
        }
    }
}
