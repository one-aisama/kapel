//! Harness-neutral content of a system: parts, hooks and the moments they run at.

use kapel_env::class::{Class, Topic};
use kapel_model::Role;
use serde::{Deserialize, Serialize};

/// One element of a system. A sequence of steps is a `Vec<Part>`; its order is the sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub id: String,
    pub description: String,
    /// Where the element is stored.
    pub location: String,
    pub body: String,
    /// The role variants the part belongs to; empty means every role (R-013).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<Role>,
}

/// The first refused field of a part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartError {
    pub field: String,
}

impl Part {
    /// Refuses a blank id, description or location, and a role without a variant.
    /// The body is the caller's concern.
    pub fn check(&self) -> Result<(), PartError> {
        let required = [
            ("id", &self.id),
            ("description", &self.description),
            ("location", &self.location),
        ];
        if let Some((field, _)) = required.iter().find(|(_, value)| value.trim().is_empty()) {
            return Err(PartError { field: (*field).into() });
        }
        if self.roles.iter().any(|r| matches!(r, Role::Program | Role::Owner)) {
            return Err(PartError { field: "roles".into() });
        }
        Ok(())
    }
}

/// The kind of action a hook applies to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Any,
    RunCommand,
    ChangeFile,
}

/// The point of the work at which a hook runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Moment {
    SessionStart,
    BeforeAction,
    AfterAction,
    TurnEnd,
}

/// A command or program (the part's body) run at a moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    pub part: Part,
    pub moment: Moment,
    pub action: ActionKind,
    pub enabled: bool,
    pub class: Class,
    pub topic: Topic,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hook() -> Hook {
        Hook {
            part: Part {
                id: "format".into(),
                description: "Formats changed files".into(),
                location: "hooks/format".into(),
                body: "fmt".into(),
                roles: Vec::new(),
            },
            moment: Moment::AfterAction,
            action: ActionKind::ChangeFile,
            enabled: true,
            class: Class::Quality,
            topic: Topic::Other,
        }
    }

    #[test]
    fn hook_survives_serde_round_trip() {
        let text = serde_json::to_string(&hook()).unwrap();
        assert_eq!(serde_json::from_str::<Hook>(&text).unwrap(), hook());
    }

    #[test]
    fn unknown_moment_is_rejected() {
        let mut value = serde_json::to_value(hook()).unwrap();
        value["moment"] = "whenever".into();
        assert!(serde_json::from_value::<Hook>(value).is_err());
    }

    #[test]
    fn hook_without_class_or_topic_is_rejected() {
        for field in ["class", "topic"] {
            let mut value = serde_json::to_value(hook()).unwrap();
            value.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<Hook>(value).is_err(), "{field}");
        }
    }

    #[test]
    fn part_without_roles_parses_and_serializes_unchanged() {
        let old = r#"{"id":"a","description":"d","location":"l","body":"b"}"#;
        let part: Part = serde_json::from_str(old).unwrap();
        assert!(part.roles.is_empty());
        assert_eq!(serde_json::to_string(&part).unwrap(), old);
    }

    #[test]
    fn each_blank_field_is_refused_by_name() {
        assert_eq!(hook().part.check(), Ok(()));
        for field in ["id", "description", "location"] {
            let mut value = serde_json::to_value(hook().part).unwrap();
            value[field] = "  ".into();
            let part: Part = serde_json::from_value(value).unwrap();
            assert_eq!(part.check().unwrap_err().field, field);
        }
    }
}
