//! The checks before a next central session of a project starts (R-141).

use kapel_core::core::CoreError;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_sessions::{Registry, SessionRecord, SessionState};

/// The event that links a finished central session to the one that continues it.
pub const HANDOVER: &str = "center_handover";

/// Why a central session could not be replaced.
#[derive(Debug, thiserror::Error)]
pub enum HandoverError {
    #[error("the new record is not a central session")]
    NotACenter,
    #[error("the new central session names no connection")]
    NoConnection,
    #[error("{0} is not a central session of this project")]
    UnknownPrevious(String),
    #[error("central session {0} is still open")]
    AnotherOpen(String),
    #[error(transparent)]
    Core(#[from] CoreError),
}

fn is_center(rec: &SessionRecord) -> bool {
    rec.role == Role::Center && rec.started_by.is_none()
}

/// The refusals only: nothing is written. `previous` may be open; no other central session of the project may be.
#[allow(dead_code, reason = "used by the start of the next central session in a later unit")]
pub(crate) fn check_next(
    events: &[Recorded],
    project: &str,
    new: &SessionRecord,
    previous: Option<&str>,
) -> Result<(), HandoverError> {
    if !is_center(new) {
        return Err(HandoverError::NotACenter);
    }
    if new.connection.is_none() {
        return Err(HandoverError::NoConnection);
    }
    let registry = Registry::from_events(events);
    let mut centers = registry.by_project_role(project, Role::Center);
    centers.retain(|e| is_center(&e.record));
    if let Some(number) = previous
        && !centers.iter().any(|e| e.record.number == number)
    {
        return Err(HandoverError::UnknownPrevious(number.into()));
    }
    let other = centers.iter().find(|e| {
        let open = e.state.is_none_or(|s: SessionState| !s.is_terminal());
        open && Some(e.record.number.as_str()) != previous
    });
    match other {
        Some(other) => Err(HandoverError::AnotherOpen(other.record.number.clone())),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::record_created;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SystemRef};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn rec(number: &str, role: Role, by: Option<&str>, connection: Option<&str>) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: "dev-a".into(),
            folder: "f".into(),
            role,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: by.map(Into::into),
            connection: connection.map(Into::into),
        }
    }

    fn center(number: &str, connection: &str) -> SessionRecord {
        rec(number, Role::Center, None, Some(connection))
    }

    #[test]
    fn refusals_table() -> R {
        let dir = TestDir::new("handover", "check")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &center("1", "a"), "p")?;
        record_created(&mut core, &center("2", "a"), "q")?;
        record_created(&mut core, &rec("3", Role::Center, Some("1"), Some("a")), "p")?;
        let rows = [
            (rec("9", Role::Executor, None, Some("b")), Some("1"), "NotACenter"),
            (rec("9", Role::Center, Some("1"), Some("b")), Some("1"), "NotACenter"),
            (rec("9", Role::Center, None, None), Some("1"), "NoConnection"),
            (center("9", "b"), Some("2"), "UnknownPrevious(\"2\")"),
            (center("9", "b"), Some("3"), "UnknownPrevious(\"3\")"),
            (center("9", "b"), None, "AnotherOpen(\"1\")"),
            (center("9", "b"), Some("1"), "Ok"),
        ];
        for (new, previous, expected) in rows {
            let got = match check_next(core.events_after(0), "p", &new, previous) {
                Ok(()) => "Ok".to_string(),
                Err(e) => format!("{e:?}"),
            };
            assert_eq!(got, expected);
        }
        Ok(())
    }
}
