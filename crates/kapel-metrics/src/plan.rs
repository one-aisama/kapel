//! The plan change read from the data of a plan_change event (R-105).

use serde_json::Value;

/// One change of the plan, read from the data of a plan_change event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanChange {
    Added { has_parent: bool },
    Removed,
    Changed,
}

impl PlanChange {
    /// Reads `data.change`; an unknown or missing value gives `None`.
    pub fn from_data(data: &Value) -> Option<Self> {
        match data.get("change")?.as_str()? {
            "added" => {
                let parent = data.get("parent").and_then(Value::as_str);
                Some(Self::Added {
                    has_parent: parent.is_some_and(|p| !p.is_empty()),
                })
            }
            "removed" => Some(Self::Removed),
            "changed" => Some(Self::Changed),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_change_and_the_parent_of_added() {
        let read = |v: Value| PlanChange::from_data(&v);
        let empty = serde_json::json!({"change": "added", "parent": ""});
        let named = serde_json::json!({"change": "added", "parent": "U-1"});
        let none = serde_json::json!({"change": "added"});
        assert_eq!(read(empty), Some(PlanChange::Added { has_parent: false }));
        assert_eq!(read(named), Some(PlanChange::Added { has_parent: true }));
        assert_eq!(read(none), Some(PlanChange::Added { has_parent: false }));
        assert_eq!(
            read(serde_json::json!({"change": "removed"})),
            Some(PlanChange::Removed)
        );
        assert_eq!(
            read(serde_json::json!({"change": "changed"})),
            Some(PlanChange::Changed)
        );
        assert_eq!(read(serde_json::json!({"change": "moved"})), None);
        assert_eq!(read(serde_json::json!({})), None);
    }
}
