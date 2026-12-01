//! Session record: parameters, creation and resume by number (R-004, R-013).

use crate::params::{Effort, ParamError, Permissions, RoleVariant, SystemRef, variant_for};
use kapel_model::Role;
use serde::{Deserialize, Serialize};

/// Errors of session creation.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SessionError {
    #[error("field `{0}` must not be empty")]
    Empty(&'static str),
    #[error(transparent)]
    Param(#[from] ParamError),
}

/// What the owner chooses for a new session; the system is not part of it.
#[derive(Debug, Clone)]
pub struct NewSession {
    pub device: String,
    pub folder: String,
    pub role: Role,
    pub model: String,
    pub effort: Effort,
    pub permissions: Permissions,
    /// Number of the session that started this one; None for the center's own.
    pub started_by: Option<String>,
}

/// A session with all its parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionRecord {
    pub number: String,
    pub device: String,
    pub folder: String,
    pub role: Role,
    pub model: String,
    pub effort: Effort,
    pub permissions: Permissions,
    pub system: SystemRef,
    pub variant: RoleVariant,
    pub resumes: Option<String>,
    /// Number of the session that started this one; None for the center's own.
    #[serde(default)]
    pub started_by: Option<String>,
    /// Name of the connection the session runs on; None for records written before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
}

impl SessionRecord {
    /// Validate the owner's parameters; the system comes from the project.
    pub fn new(p: NewSession, system: SystemRef, number: String) -> Result<Self, SessionError> {
        for (name, value) in [("device", &p.device), ("folder", &p.folder), ("model", &p.model)] {
            if value.trim().is_empty() {
                return Err(SessionError::Empty(name));
            }
        }
        Ok(Self {
            number,
            device: p.device,
            folder: p.folder,
            role: p.role,
            model: p.model,
            effort: p.effort,
            permissions: p.permissions,
            system,
            variant: variant_for(p.role)?,
            resumes: None,
            started_by: p.started_by,
            connection: None,
        })
    }

    /// Continue a closed session: same parameters, link to the old number (R-004).
    pub fn resume(closed: &SessionRecord, number: String) -> Self {
        Self {
            number,
            resumes: Some(closed.number.clone()),
            ..closed.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(role: Role) -> NewSession {
        NewSession {
            device: "dev-1".into(),
            folder: "work/app".into(),
            role,
            model: "model-x".into(),
            effort: Effort::High,
            permissions: Permissions::AcceptEdits,
            started_by: None,
        }
    }

    fn system() -> SystemRef {
        SystemRef {
            name: "sys".into(),
            package_version: "1.2".into(),
        }
    }

    fn make(role: Role) -> Result<SessionRecord, SessionError> {
        SessionRecord::new(params(role), system(), "S-1".into())
    }

    #[test]
    fn keeps_each_parameter() -> Result<(), SessionError> {
        let r = make(Role::Executor)?;
        assert_eq!(
            (r.device.as_str(), r.folder.as_str(), r.model.as_str()),
            ("dev-1", "work/app", "model-x")
        );
        assert_eq!(
            (r.role, r.effort, r.permissions, r.variant),
            (
                Role::Executor,
                Effort::High,
                Permissions::AcceptEdits,
                RoleVariant::Executor
            )
        );
        assert_eq!((r.system, r.number, r.resumes), (system(), "S-1".into(), None));
        Ok(())
    }

    #[test]
    fn empty_fields_are_errors() {
        for field in ["device", "folder", "model"] {
            let mut p = params(Role::Center);
            match field {
                "device" => p.device = "  ".into(),
                "folder" => p.folder = String::new(),
                _ => p.model = " \t".into(),
            }
            let got = SessionRecord::new(p, system(), "S-1".into());
            assert_eq!(got, Err(SessionError::Empty(field)));
        }
    }

    #[test]
    fn program_role_has_no_variant() {
        let err = ParamError::NoVariant(Role::Program);
        assert_eq!(make(Role::Program), Err(SessionError::Param(err)));
    }

    #[test]
    fn resume_keeps_parameters_and_links() -> Result<(), SessionError> {
        let old = make(Role::Reviewer)?;
        let new = SessionRecord::resume(&old, "S-2".into());
        assert_eq!((new.number.as_str(), new.resumes.as_deref()), ("S-2", Some("S-1")));
        let same = SessionRecord {
            number: "S-1".into(),
            resumes: None,
            ..new
        };
        assert_eq!(same, old);
        Ok(())
    }

    #[test]
    fn json_round_trip_and_unknown_fields() -> Result<(), Box<dyn std::error::Error>> {
        let r = make(Role::Center)?;
        let text = serde_json::to_string(&r)?;
        assert_eq!(serde_json::from_str::<SessionRecord>(&text)?, r);
        let extra = text.replacen('{', "{\"extra\":1,", 1);
        assert!(serde_json::from_str::<SessionRecord>(&extra).is_err());
        Ok(())
    }

    #[test]
    fn started_by_round_trips_and_old_json_parses() -> Result<(), Box<dyn std::error::Error>> {
        let mut p = params(Role::Executor);
        p.started_by = Some("S-0".into());
        let r = SessionRecord::new(p, system(), "S-1".into())?;
        assert_eq!(r.started_by.as_deref(), Some("S-0"));
        let text = serde_json::to_string(&r)?;
        assert_eq!(serde_json::from_str::<SessionRecord>(&text)?, r);
        let none = serde_json::to_string(&make(Role::Center)?)?;
        assert_eq!(serde_json::from_str::<SessionRecord>(&none)?.started_by, None);
        let old = none.replace(",\"started_by\":null", "");
        assert_ne!(old, none);
        assert_eq!(serde_json::from_str::<SessionRecord>(&old)?.started_by, None);
        Ok(())
    }

    #[test]
    fn connection_round_trips_resumes_and_is_absent_when_none() -> Result<(), Box<dyn std::error::Error>> {
        let mut r = make(Role::Executor)?;
        // Without a connection there is no key, which is also how old JSON looks.
        let old = serde_json::to_string(&r)?;
        assert!(!old.contains("\"connection\""));
        assert_eq!(serde_json::from_str::<SessionRecord>(&old)?, r);
        r.connection = Some("conn-a".into());
        let text = serde_json::to_string(&r)?;
        assert_eq!(serde_json::from_str::<SessionRecord>(&text)?, r);
        let resumed = SessionRecord::resume(&r, "S-2".into());
        assert_eq!(resumed.connection.as_deref(), Some("conn-a"));
        Ok(())
    }

    #[test]
    fn resume_keeps_the_starter() -> Result<(), SessionError> {
        let mut p = params(Role::Executor);
        p.started_by = Some("S-0".into());
        let old = SessionRecord::new(p, system(), "S-1".into())?;
        let new = SessionRecord::resume(&old, "S-2".into());
        assert_eq!(new.started_by.as_deref(), Some("S-0"));
        Ok(())
    }
}
