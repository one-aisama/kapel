//! System author start: a center session that writes a system, only inside its own folder (R-011, R-014, R-006).

use std::path::PathBuf;

use kapel_model::Role;

use crate::start::{Refused, Started, WorkerRequest, admit};

/// The start of a session that writes a system, with the given prompt. It is a center session on no unit;
/// its only write root is its own folder.
pub fn start_system_author(req: WorkerRequest, project: &str, prompt: String) -> Result<Started, Box<Refused>> {
    let record = admit(req, Role::Center, project, "")?;
    Ok(Started {
        prompt,
        write_roots: vec![PathBuf::from(&record.folder)],
        record,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decision::Effect;
    use crate::start::StartError;
    use crate::start::tests::request;
    use crate::workrules::author_rules;

    fn author() -> WorkerRequest {
        let mut req = request();
        req.session.role = Role::Center;
        req
    }

    fn start(req: WorkerRequest) -> Result<Started, Box<Refused>> {
        start_system_author(req, "p", "write a system".into())
    }

    #[test]
    fn the_author_starts_as_a_center_and_its_folder_is_the_only_write_root() {
        let got = start(author()).expect("started");
        assert_eq!(got.record.role, Role::Center);
        assert_eq!(got.prompt, "write a system");
        assert_eq!(got.write_roots, [PathBuf::from(&got.record.folder)]);
    }

    #[test]
    fn bash_has_no_allow_rule() {
        let rules = author_rules();
        assert!(!rules.iter().any(|r| r.tool == "Bash" && r.effect == Effect::Allow));
    }

    #[test]
    fn a_wrong_role_is_refused_with_the_event() {
        let got = start(request()).expect_err("refused");
        assert_eq!(got.error, StartError::WrongRole(Role::Executor));
        assert_eq!(got.event.expect("event").kind, "session_start_rejected");
    }

    #[cfg(unix)]
    #[test]
    fn the_launch_on_linux_adds_the_folder_and_allows_a_write_only_inside_it() {
        use kapel_claude::Incoming;
        use kapel_claude::session::Answer;
        use kapel_device::card::Os;
        use serde_json::json;

        let got = start(author()).expect("started");
        let mut launch = got.launch(Os::Linux, author_rules()).expect("launch");
        assert!(launch.args.contains(&format!("--add-dir={}", got.record.folder)));
        let mut write = |folder: &str| {
            (launch.rule)(&Incoming::CanUseTool {
                request_id: "q".into(),
                tool_name: "Write".into(),
                input: json!({ "file_path": format!("{folder}/system.toml") }),
            })
        };
        let inside = write(&got.record.folder);
        assert!(matches!(inside, Some(Answer::Allow)), "{inside:?}");
        let outside = write("/elsewhere");
        assert!(
            matches!(&outside, Some(Answer::Deny(m)) if m.starts_with("write guard: ")),
            "{outside:?}"
        );
    }
}
