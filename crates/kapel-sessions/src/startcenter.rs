//! Center start: the center session of the product only reads and decides, with no write root (R-014, R-006, R-005).

use crate::start::{Refused, Started, WorkerRequest, admit};
use kapel_model::Role;

/// The start of a center session on a unit, with the given prompt. It gets no write root:
/// the program carries its decision out.
pub fn start_center(req: WorkerRequest, project: &str, unit: &str, prompt: String) -> Result<Started, Box<Refused>> {
    let record = admit(req, Role::Center, project, unit)?;
    Ok(Started {
        record,
        prompt,
        write_roots: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start::StartError;
    use crate::start::tests::request;
    use crate::workrules::center_rules;
    use kapel_claude::Incoming;
    use kapel_claude::session::Answer;
    use kapel_device::card::Os;
    use serde_json::json;

    fn center() -> WorkerRequest {
        let mut req = request();
        req.session.role = Role::Center;
        req
    }

    fn start(req: WorkerRequest) -> Result<Started, Box<Refused>> {
        start_center(req, "p", "U-001", "decide".into())
    }

    #[test]
    fn a_center_starts_with_the_given_prompt_and_no_write_root() {
        let got = start(center()).expect("started");
        assert_eq!(got.record.role, Role::Center);
        assert_eq!(got.prompt, "decide");
        assert!(got.write_roots.is_empty());
    }

    #[test]
    fn a_non_center_record_is_refused_with_the_event() {
        let got = start(request()).expect_err("refused");
        assert_eq!(got.error, StartError::WrongRole(Role::Executor));
        let event = got.event.expect("event");
        assert_eq!(event.kind, "session_start_rejected");
        assert_eq!(event.data["unit"], "U-001");
    }

    #[test]
    fn a_launched_center_rule_denies_a_write_inside_the_folder() {
        let got = start(center()).expect("started");
        let os = if cfg!(windows) { Os::Windows } else { Os::Linux };
        let mut rule = got.launch(os, center_rules()).expect("launch").rule;
        let path = std::path::Path::new(&got.record.folder).join("a.rs");
        let answer = rule(&Incoming::CanUseTool {
            request_id: "q".into(),
            tool_name: "Write".into(),
            input: json!({ "file_path": path }),
        });
        assert!(
            matches!(&answer, Some(Answer::Deny(m)) if m.starts_with("write guard: ")),
            "{answer:?}"
        );
    }
}
