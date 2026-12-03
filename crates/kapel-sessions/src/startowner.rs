//! Owner start: a center, executor or reviewer session the owner creates, with no unit (R-004).

use crate::decision::PermRule;
use crate::start::{Refused, StartError, Started, WorkerRequest, admit, refused};
use crate::workerinput::InputError;
use crate::workrules::{center_rules, executor_rules, reviewer_rules};
use kapel_model::Role;
use std::path::PathBuf;

/// The start of a session the owner creates. An executor writes in its folder; a center and a reviewer
/// get no write root. The program and the owner are not session roles, so their records are refused.
pub fn start_owner(request: WorkerRequest, project: &str, prompt: String) -> Result<Started, Box<Refused>> {
    let role = request.session.role;
    let record = admit(request, role, project, "").map_err(without_unit)?;
    if prompt.trim().is_empty() {
        let error = StartError::Input(InputError::MissingTask);
        return Err(refused(&record, project, None, error));
    }
    let write_roots = match record.role {
        Role::Executor => vec![PathBuf::from(&record.folder)],
        Role::Center | Role::Reviewer | Role::Program | Role::Owner => Vec::new(),
    };
    Ok(Started {
        record,
        prompt,
        write_roots,
    })
}

/// The built-in rules of a session the owner creates; empty, so nothing is allowed, for other roles.
pub fn owner_rules(role: Role) -> Vec<PermRule> {
    match role {
        Role::Center => center_rules(),
        Role::Executor => executor_rules(),
        Role::Reviewer => reviewer_rules(),
        Role::Program | Role::Owner => Vec::new(),
    }
}

/// An owner's session has no unit, so the event of its refusal names none.
fn without_unit(mut refusal: Box<Refused>) -> Box<Refused> {
    if let Some(data) = refusal.event.as_mut().and_then(|event| event.data.as_object_mut()) {
        data.remove("unit");
    }
    refusal
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{ParamError, Permissions};
    use crate::record::SessionError;
    use crate::start::tests::request;

    fn of_role(role: Role) -> WorkerRequest {
        let mut req = request();
        req.session.role = role;
        req
    }

    fn start(req: WorkerRequest, prompt: &str) -> Result<Started, Box<Refused>> {
        start_owner(req, "p", prompt.into())
    }

    fn assert_refused(req: WorkerRequest, prompt: &str, error: StartError) {
        let got = start(req, prompt).expect_err("refused");
        let event = got.event.expect("event");
        assert_eq!(
            (event.kind.as_str(), event.project.as_str()),
            ("session_start_rejected", "p")
        );
        assert_eq!(event.data.get("unit"), None);
        assert_eq!(event.data["reason"], error.to_string());
        assert_eq!(got.error, error);
    }

    #[test]
    fn each_role_starts_with_its_write_roots_and_rules() {
        let folder = vec![std::env::temp_dir().join("wt")];
        let cases = [
            (Role::Center, Vec::new(), center_rules()),
            (Role::Executor, folder, executor_rules()),
            (Role::Reviewer, Vec::new(), reviewer_rules()),
        ];
        for (role, roots, rules) in cases {
            let got = start(of_role(role), "do it").expect("started");
            assert_eq!((got.record.role, got.prompt.as_str()), (role, "do it"));
            assert_eq!(got.write_roots, roots);
            assert_eq!(owner_rules(role), rules);
        }
    }

    #[test]
    fn program_and_owner_roles_are_refused_and_have_no_rules() {
        for role in [Role::Program, Role::Owner] {
            let got = start(of_role(role), "do it").expect_err("refused");
            let error = SessionError::Param(ParamError::NoVariant(role));
            assert_eq!(got.error, StartError::Record(error));
            assert_eq!(got.event, None);
            assert!(owner_rules(role).is_empty());
        }
    }

    #[test]
    fn blank_prompt_is_refused_with_an_event_without_a_unit() {
        for prompt in ["", " \n\t"] {
            let error = StartError::Input(InputError::MissingTask);
            assert_refused(of_role(Role::Center), prompt, error);
        }
    }

    #[test]
    fn refusal_of_the_start_checks_has_an_event_without_a_unit() {
        let mut req = request();
        req.session.permissions = Permissions::Bypass;
        let error = StartError::UnguardedPermissions(Permissions::Bypass);
        assert_refused(req, "do it", error);
    }
}
