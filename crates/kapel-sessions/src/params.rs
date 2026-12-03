//! Session parameters: effort, permissions, role variant, system reference (R-013).

use kapel_model::Role;
use serde::{Deserialize, Serialize};

/// Reasoning effort; closed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
    Max,
}

/// Permission mode; closed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permissions {
    Default,
    AcceptEdits,
    Plan,
    Bypass,
}

impl Permissions {
    /// The value of the harness's permission mode flag.
    pub fn flag(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::AcceptEdits => "acceptEdits",
            Self::Plan => "plan",
            Self::Bypass => "bypassPermissions",
        }
    }
}

/// Role variant of the system text (R-013); closed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleVariant {
    Orchestrator,
    Executor,
    Reviewer,
}

/// The system the project passes to a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemRef {
    pub name: String,
    pub package_version: String,
}

/// Errors of session parameters.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ParamError {
    #[error("role {0:?} has no variant")]
    NoVariant(Role),
}

/// Variant for a role (R-013); program and owner have none.
pub fn variant_for(role: Role) -> Result<RoleVariant, ParamError> {
    match role {
        Role::Center => Ok(RoleVariant::Orchestrator),
        Role::Executor => Ok(RoleVariant::Executor),
        Role::Reviewer => Ok(RoleVariant::Reviewer),
        Role::Program | Role::Owner => Err(ParamError::NoVariant(role)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_for_all_roles() {
        assert_eq!(variant_for(Role::Center), Ok(RoleVariant::Orchestrator));
        assert_eq!(variant_for(Role::Executor), Ok(RoleVariant::Executor));
        assert_eq!(variant_for(Role::Reviewer), Ok(RoleVariant::Reviewer));
        assert_eq!(variant_for(Role::Program), Err(ParamError::NoVariant(Role::Program)));
        assert_eq!(variant_for(Role::Owner), Err(ParamError::NoVariant(Role::Owner)));
    }

    fn round_trip<T>(value: T, text: &str) -> Result<(), serde_json::Error>
    where
        T: Serialize + for<'a> Deserialize<'a> + PartialEq + std::fmt::Debug,
    {
        let json = serde_json::to_string(&value)?;
        assert_eq!(json, format!("\"{text}\""));
        assert_eq!(serde_json::from_str::<T>(&json)?, value);
        Ok(())
    }

    #[test]
    fn enums_round_trip() -> Result<(), serde_json::Error> {
        for (v, t) in [
            (Effort::Low, "low"),
            (Effort::Medium, "medium"),
            (Effort::High, "high"),
            (Effort::Max, "max"),
        ] {
            round_trip(v, t)?;
        }
        for (v, t) in [
            (Permissions::Default, "default"),
            (Permissions::AcceptEdits, "accept_edits"),
            (Permissions::Plan, "plan"),
            (Permissions::Bypass, "bypass"),
        ] {
            round_trip(v, t)?;
        }
        for (v, t) in [
            (RoleVariant::Orchestrator, "orchestrator"),
            (RoleVariant::Executor, "executor"),
            (RoleVariant::Reviewer, "reviewer"),
        ] {
            round_trip(v, t)?;
        }
        Ok(())
    }

    #[test]
    fn each_permission_mode_has_its_flag() {
        for (mode, flag) in [
            (Permissions::Default, "default"),
            (Permissions::AcceptEdits, "acceptEdits"),
            (Permissions::Plan, "plan"),
            (Permissions::Bypass, "bypassPermissions"),
        ] {
            assert_eq!(mode.flag(), flag);
        }
    }

    #[test]
    fn foreign_values_are_rejected() {
        assert!(serde_json::from_str::<Effort>("\"extreme\"").is_err());
        assert!(serde_json::from_str::<Permissions>("\"yolo\"").is_err());
        assert!(serde_json::from_str::<RoleVariant>("\"owner\"").is_err());
    }
}
