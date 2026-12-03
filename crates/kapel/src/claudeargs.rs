//! The command line of a Claude Code session: its flags and the local launch (R-005, R-013, R-057).

use kapel_gate::reviewban::WRITE_TOOLS;
use kapel_model::Role;
use kapel_sessions::{Effort, SessionRecord};
use std::path::Path;

/// The arguments for program `sh` that runs `claude` in `folder`; `extra` goes last.
pub(crate) fn claude_args(record: &SessionRecord, claude: &str, folder: &Path, extra: Vec<String>) -> Vec<String> {
    let folder = folder.to_string_lossy();
    // A session has no working directory of its own, so a shell enters the folder first.
    let mut args: Vec<String> = ["-c", r#"cd "$1" && shift && exec "$@""#, "sh", &folder, claude]
        .map(String::from)
        .into();
    args.extend(claude_flags(record, extra));
    args
}

/// The flags of `claude` itself; `extra` goes last.
pub(crate) fn claude_flags(record: &SessionRecord, extra: Vec<String>) -> Vec<String> {
    let effort = match record.effort {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
        Effort::Max => "max",
    };
    let mut flags: Vec<String> = [
        "--output-format",
        "stream-json",
        "--verbose",
        "--input-format",
        "stream-json",
        "--model",
        &record.model,
        "--effort",
        effort,
        "--permission-prompt-tool",
        "stdio",
        "--permission-mode",
        record.permissions.flag(),
        "--setting-sources=",
    ]
    .map(String::from)
    .into();
    if record.role == Role::Reviewer {
        // The ban lives in the tool set of the session, not in the text of its task (R-057).
        let banned = [&WRITE_TOOLS[..], &["MultiEdit"]].concat().join(",");
        flags.extend(["--disallowedTools".to_string(), banned]);
    }
    flags.extend(extra);
    flags
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_sessions::{NewSession, Permissions, SystemRef};

    fn record(role: Role) -> Result<SessionRecord, kapel_sessions::SessionError> {
        let session = NewSession {
            device: "local".into(),
            folder: "work/app".into(),
            role,
            model: "model-a".into(),
            effort: Effort::High,
            permissions: Permissions::Default,
            started_by: None,
        };
        let system = SystemRef {
            name: "demo".into(),
            package_version: "3".into(),
        };
        SessionRecord::new(session, system, "1".into())
    }

    #[test]
    fn the_whole_list_enters_the_folder_and_ends_with_the_extra_words() -> Result<(), kapel_sessions::SessionError> {
        let record = record(Role::Executor)?;
        let extra = vec!["--settings".to_string(), "{}".to_string()];
        let got = claude_args(&record, "claude", Path::new("work/app"), extra);
        let expected = [
            "-c",
            r#"cd "$1" && shift && exec "$@""#,
            "sh",
            "work/app",
            "claude",
            "--output-format",
            "stream-json",
            "--verbose",
            "--input-format",
            "stream-json",
            "--model",
            "model-a",
            "--effort",
            "high",
            "--permission-prompt-tool",
            "stdio",
            "--permission-mode",
            "default",
            "--setting-sources=",
            "--settings",
            "{}",
        ];
        assert_eq!(got, expected);
        Ok(())
    }

    #[test]
    fn only_the_reviewer_flags_ban_the_write_tools() -> Result<(), kapel_sessions::SessionError> {
        let flags = claude_flags(&record(Role::Reviewer)?, vec!["--settings".into()]);
        let ban = ["--disallowedTools", "Edit,Write,NotebookEdit,MultiEdit", "--settings"];
        assert!(flags.ends_with(&ban.map(String::from)), "{flags:?}");
        for role in [Role::Executor, Role::Center] {
            let flags = claude_flags(&record(role)?, Vec::new());
            assert!(!flags.iter().any(|flag| flag == "--disallowedTools"), "{flags:?}");
        }
        Ok(())
    }
}
