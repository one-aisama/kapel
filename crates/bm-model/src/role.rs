//! Role of a step author (center, executor, reviewer, program, owner) and an environment value or explicit "no data" (R-131).

use serde::{Deserialize, Serialize};

/// Who made a step; closed list. Unknown JSON values are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Center,
    Executor,
    Reviewer,
    Program,
    Owner,
}

impl Role {
    /// Short English label for display; translations live in `locales/`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Center => "center",
            Self::Executor => "executor",
            Self::Reviewer => "reviewer",
            Self::Program => "program",
            Self::Owner => "owner",
        }
    }
}

/// A value given by an environment, or an explicit "no data" naming the environment wrapper (R-131).
/// In JSON `{"value": ..}` differs from `{"no_data": "<wrapper>"}`, so "no data" is never an empty field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvValue<T> {
    Value(T),
    /// The environment cannot give this value; holds the wrapper name.
    NoData(String),
}

impl<T> EnvValue<T> {
    /// The value, if the environment gave one.
    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Value(v) => Some(v),
            Self::NoData(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [(Role, &str, &str); 5] = [
        (Role::Center, "center", "center"),
        (Role::Executor, "executor", "executor"),
        (Role::Reviewer, "reviewer", "reviewer"),
        (Role::Program, "program", "program"),
        (Role::Owner, "owner", "owner"),
    ];

    #[test]
    fn role_roundtrip_and_label() -> Result<(), serde_json::Error> {
        for (r, machine, label) in ALL {
            let json = serde_json::to_string(&r)?;
            assert_eq!(json, format!("\"{machine}\""));
            assert_eq!(serde_json::from_str::<Role>(&json)?, r);
            assert_eq!(r.label(), label);
        }
        Ok(())
    }

    #[test]
    fn every_value_has_a_russian_translation() -> Result<(), toml::de::Error> {
        let keys = crate::ru_keys("role")?;
        assert_eq!(keys.len(), ALL.len());
        for (_, machine, _) in ALL {
            assert!(keys.iter().any(|k| k == machine), "{machine}");
        }
        Ok(())
    }

    #[test]
    fn foreign_role_is_error() {
        for bad in ["\"admin\"", "\"Center\"", "\"centre\"", "\"\"", "1", "null"] {
            assert!(serde_json::from_str::<Role>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn env_value_roundtrip() -> Result<(), serde_json::Error> {
        let cases = [
            (EnvValue::Value("rules".to_string()), r#"{"value":"rules"}"#),
            (
                EnvValue::NoData("claude_code".to_string()),
                r#"{"no_data":"claude_code"}"#,
            ),
        ];
        for (v, json) in cases {
            assert_eq!(serde_json::to_string(&v)?, json);
            assert_eq!(serde_json::from_str::<EnvValue<String>>(json)?, v);
        }
        Ok(())
    }

    #[test]
    fn no_data_differs_from_empty() -> Result<(), serde_json::Error> {
        let empty = EnvValue::Value(String::new());
        let none = EnvValue::<String>::NoData("claude_code".into());
        assert_ne!(empty, none);
        assert_ne!(serde_json::to_string(&empty)?, serde_json::to_string(&none)?);
        assert_eq!(empty.value(), Some(&String::new()));
        assert_eq!(none.value(), None);
        assert!(serde_json::from_str::<EnvValue<String>>(r#"{"other":1}"#).is_err());
        Ok(())
    }
}
