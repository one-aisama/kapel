//! The command line of a Claude Code session: its flags (R-005, R-013, R-057).

use kapel_gate::reviewban::WRITE_TOOLS;
use kapel_model::Role;
use kapel_sessions::{Effort, SessionRecord};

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
    // The write guard cannot judge PowerShell commands as strictly as Bash lines, so no role gets the tool (R-006).
    let mut banned = vec!["PowerShell"];
    if record.role == Role::Reviewer {
        // The ban lives in the tool set of the session, not in the text of its task (R-057).
        banned.extend(WRITE_TOOLS);
        banned.push("MultiEdit");
    }
    flags.extend(["--disallowedTools".to_string(), banned.join(",")]);
    flags.extend(extra);
    flags
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remotelaunch::launcher_text;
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
    fn the_whole_list_ends_with_the_extra_words() -> Result<(), kapel_sessions::SessionError> {
        let record = record(Role::Executor)?;
        let extra = vec!["--settings".to_string(), "{}".to_string()];
        let got = claude_flags(&record, extra);
        let expected = [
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
            "--disallowedTools",
            "PowerShell",
            "--settings",
            "{}",
        ];
        assert_eq!(got, expected);
        Ok(())
    }

    #[test]
    fn every_role_bans_powershell_and_only_the_reviewer_the_write_tools() -> Result<(), kapel_sessions::SessionError> {
        for (role, banned) in [
            (Role::Executor, "PowerShell"),
            (Role::Center, "PowerShell"),
            (Role::Reviewer, "PowerShell,Edit,Write,NotebookEdit,MultiEdit"),
        ] {
            let flags = claude_flags(&record(role)?, vec!["--settings".into()]);
            let ban = ["--disallowedTools", banned, "--settings"];
            assert!(flags.ends_with(&ban.map(String::from)), "{flags:?}");
            assert_eq!(flags.iter().filter(|flag| *flag == "--disallowedTools").count(), 1);
            let text = launcher_text("C:\\work", "claude", &flags);
            let quoted = format!("\"--disallowedTools\" \"{banned}\"");
            assert!(text.as_ref().is_ok_and(|text| text.contains(&quoted)), "{text:?}");
        }
        Ok(())
    }
}
