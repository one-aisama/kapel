//! Worker start request: record, role and input checks with a journalled refusal (R-095, R-015, R-005, R-016).

use crate::params::{Permissions, SystemRef};
use crate::record::{NewSession, SessionError, SessionRecord};
use crate::startset::{StartItem, check_start_set};
use crate::stream::{NewEvent, new_event};
use crate::workerinput::{InputError, WorkerInput, check_worker_input};
use kapel_model::Role;
use serde_json::json;
use std::path::Path;

/// What is asked for at the start of a worker.
#[derive(Debug, Clone)]
pub struct WorkerRequest {
    pub session: NewSession,
    pub system: SystemRef,
    pub number: String,
    pub inputs: Vec<WorkerInput>,
    pub items: Vec<StartItem>,
}

/// Why a start is refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum StartError {
    #[error(transparent)]
    Record(SessionError),
    #[error("the start does not take the role {}", .0.label())]
    WrongRole(Role),
    #[error("start input refused: {0:?}")]
    Input(InputError),
    #[error("start items outside the project's system: {0:?}")]
    Foreign(Vec<StartItem>),
    #[error("the folder of a worker must be absolute")]
    RelativeFolder,
    #[error("permissions {0:?} write without a permission request, past the write guard")]
    UnguardedPermissions(Permissions),
}

/// A refused start and its journal event; no event only when the record itself is invalid.
#[derive(Debug, PartialEq)]
pub struct Refused {
    pub error: StartError,
    pub event: Option<NewEvent>,
}

/// The record of a worker start that passed the checks of the request, for a start of `role`.
#[allow(dead_code, reason = "the first caller is the executor start of unit U-519")]
pub(crate) fn admit(
    req: WorkerRequest,
    role: Role,
    project: &str,
    unit_id: &str,
) -> Result<SessionRecord, Box<Refused>> {
    let record = SessionRecord::new(req.session, req.system, req.number).map_err(|e| {
        let error = StartError::Record(e);
        Box::new(Refused { error, event: None })
    })?;
    let checked = if record.role != role {
        Err(StartError::WrongRole(record.role))
    } else {
        check_worker_input(record.role, &req.inputs)
            .map_err(StartError::Input)
            .and_then(|()| check_start_set(record.role, &req.items).map_err(StartError::Foreign))
            .and_then(|()| check_guarded(&record))
    };
    match checked {
        Ok(()) => Ok(record),
        Err(error) => Err(refused(&record, project, Some(unit_id), error)),
    }
}

/// The write guard sees a write only as a permission request on an absolute folder (R-016).
fn check_guarded(record: &SessionRecord) -> Result<(), StartError> {
    if !Path::new(&record.folder).is_absolute() {
        return Err(StartError::RelativeFolder);
    }
    match record.permissions {
        Permissions::Default | Permissions::Plan => Ok(()),
        p @ (Permissions::AcceptEdits | Permissions::Bypass) => Err(StartError::UnguardedPermissions(p)),
    }
}

/// A refusal of a start with a valid record, with its `session_start_rejected` event.
pub(crate) fn refused(record: &SessionRecord, project: &str, unit_id: Option<&str>, error: StartError) -> Box<Refused> {
    let mut data = json!({"reason": error.to_string()});
    if let Some(unit) = unit_id {
        data["unit"] = unit.into();
    }
    let event = Some(new_event(record, project, "session_start_rejected", data));
    Box::new(Refused { error, event })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::Effort;

    fn request() -> WorkerRequest {
        WorkerRequest {
            session: NewSession {
                device: "dev-a".into(),
                folder: std::env::temp_dir().join("wt").to_string_lossy().into_owned(),
                role: Role::Executor,
                model: "m1".into(),
                effort: Effort::Low,
                permissions: Permissions::Default,
                started_by: None,
            },
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            number: "S-1".into(),
            inputs: vec![WorkerInput::Task],
            items: vec![StartItem::Rules],
        }
    }

    fn assert_refused(req: WorkerRequest, error: StartError) {
        let got = admit(req, Role::Executor, "p", "U-001").expect_err("refused");
        let event = got.event.expect("event");
        assert_eq!(
            (event.kind.as_str(), event.project.as_str()),
            ("session_start_rejected", "p")
        );
        assert_eq!(event.data["unit"], "U-001");
        assert_eq!(event.data["reason"], error.to_string());
        assert_eq!(got.error, error);
    }

    #[test]
    fn wrong_role_input_and_foreign_item_are_refused_with_the_event() {
        let mut req = request();
        req.session.role = Role::Reviewer;
        assert_refused(req, StartError::WrongRole(Role::Reviewer));
        let mut req = request();
        req.inputs.push(WorkerInput::OwnerConversation);
        let input = InputError::Foreign(vec![WorkerInput::OwnerConversation]);
        assert_refused(req, StartError::Input(input));
        let mut req = request();
        req.items.push(StartItem::HarnessMemory);
        assert_refused(req, StartError::Foreign(vec![StartItem::HarnessMemory]));
    }

    #[test]
    fn relative_folder_is_refused_with_the_event() {
        let mut req = request();
        req.session.folder = "wt".into();
        assert_refused(req, StartError::RelativeFolder);
    }

    #[test]
    fn only_default_and_plan_permissions_pass() {
        for permissions in [Permissions::AcceptEdits, Permissions::Bypass] {
            let mut req = request();
            req.session.permissions = permissions;
            assert_refused(req, StartError::UnguardedPermissions(permissions));
        }
        for permissions in [Permissions::Default, Permissions::Plan] {
            let mut req = request();
            req.session.permissions = permissions;
            assert!(admit(req, Role::Executor, "p", "U-001").is_ok());
        }
    }

    #[test]
    fn invalid_record_is_refused_without_an_event() {
        let mut req = request();
        req.session.model = " ".into();
        let got = admit(req, Role::Executor, "p", "U-001").expect_err("invalid record");
        assert_eq!(got.error, StartError::Record(SessionError::Empty("model")));
        assert_eq!(got.event, None);
    }

    #[test]
    fn refusal_without_a_unit_has_no_unit_key() {
        let error = StartError::WrongRole(Role::Executor);
        let got = refused(&crate::stream::tests::rec(), "p", None, error);
        let event = got.event.expect("event");
        assert_eq!(event.data.get("unit"), None);
        assert_eq!(event.data["reason"], got.error.to_string());
    }
}
