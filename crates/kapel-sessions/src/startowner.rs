//! Owner start: a center, executor or reviewer session the owner creates, with no unit (R-004).

use crate::decision::PermRule;
use crate::start::{Refused, StartError, Started, WorkerRequest, admit_by, check_folder, refused};
use crate::workerinput::InputError;
use crate::workrules::{center_rules, executor_rules, reviewer_rules};
use kapel_model::Role;
use std::path::PathBuf;

/// The start of a session the owner creates. An executor writes in its folder; a center and a reviewer
/// get no write root. The program and the owner are not session roles, so their records are refused.
/// The session takes whatever permissions the owner chose (R-004).
pub fn start_owner(request: WorkerRequest, project: &str, prompt: String) -> Result<Started, Box<Refused>> {
    let role = request.session.role;
    let record = admit_by(request, role, project, "", check_folder).map_err(without_unit)?;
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
    use crate::start::admit;
    use crate::start::tests::request;
    use kapel_claude::Incoming;
    use kapel_claude::session::Answer;
    use kapel_device::card::Os;
    use serde_json::{Value, json};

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
        req.session.folder = "wt".into();
        req.session.permissions = Permissions::Bypass;
        assert_refused(req, "do it", StartError::RelativeFolder);
    }

    #[test]
    fn the_owner_chooses_any_permissions_and_the_role_keeps_its_write_roots() {
        let folder = vec![std::env::temp_dir().join("wt")];
        let cases = [
            (Role::Executor, Permissions::Bypass, folder),
            (Role::Reviewer, Permissions::AcceptEdits, Vec::new()),
        ];
        for (role, permissions, roots) in cases {
            let mut req = of_role(role);
            req.session.permissions = permissions;
            let got = start(req, "do it").expect("started");
            assert_eq!((got.record.permissions, got.write_roots), (permissions, roots));
        }
    }

    #[test]
    fn a_bypass_reviewer_of_the_owner_keeps_the_write_hook_and_the_network_ask() {
        let mut req = of_role(Role::Reviewer);
        req.session.permissions = Permissions::Bypass;
        let got = start(req, "do it").expect("started");
        let os = if cfg!(windows) { Os::Windows } else { Os::Linux };
        let mut launch = got.launch(os, owner_rules(Role::Reviewer)).expect("launch");
        let file = std::env::temp_dir().join("wt").join("a.rs");
        let write = Incoming::HookCallback {
            request_id: "q".into(),
            callback_id: "write_guard".into(),
            input: json!({"hook_event_name": "PreToolUse", "tool_name": "Write", "tool_input": {"file_path": file}}),
        };
        let answer = (launch.rule)(&write);
        assert!(matches!(answer, Some(Answer::HookDeny(_))), "{answer:?}");
        let value = launch.args.iter().skip_while(|a| *a != "--settings").nth(1);
        let settings: Value = serde_json::from_str(value.expect("settings")).expect("json");
        let asks = settings["permissions"]["ask"].as_array().expect("ask list");
        assert!(asks.contains(&json!("WebFetch")), "{asks:?}");
    }

    #[test]
    fn an_agent_start_with_bypass_is_still_refused() {
        let mut req = request();
        req.session.permissions = Permissions::Bypass;
        let got = admit(req, Role::Executor, "p", "U-001").expect_err("refused");
        assert_eq!(got.error, StartError::UnguardedPermissions(Permissions::Bypass));
    }
}
