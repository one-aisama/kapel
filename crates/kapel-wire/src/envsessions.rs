//! Open sessions of the journal, as holders of an environment (R-138, R-130).

use kapel_journal::Recorded;
use kapel_sessions::Registry;
use kapel_system::envuse::OpenSession;
use kapel_system::feed::Harness;

/// Every session that is created and not started, or in a state that is not terminal, in list order.
/// The session record holds no environment: every session Kapel creates in this version is
/// a Claude Code session (R-130), so that is the environment each one holds.
pub fn open_sessions(events: &[Recorded]) -> Vec<OpenSession> {
    Registry::from_events(events)
        .list()
        .into_iter()
        .filter(|entry| entry.state.is_none_or(|state| !state.is_terminal()))
        .map(|entry| OpenSession {
            number: entry.record.number.clone(),
            project: entry.project.clone(),
            environment: Harness::ClaudeCode.name().into(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef, created_event};
    use serde_json::json;

    #[test]
    fn created_and_working_sessions_are_open_and_ended_ones_are_not() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("envsessions", "open")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let sessions: [(&str, &str, &[&str]); 5] = [
            ("10", "p", &["session_init"]),
            ("2", "q", &[]),
            ("3", "p", &["session_init", "session_result"]),
            ("4", "p", &["session_init", "session_dropped"]),
            // A rejected start ends the session in the state Error.
            ("5", "p", &["session_start_rejected"]),
        ];
        for (number, project, kinds) in sessions {
            let record = SessionRecord {
                number: number.into(),
                device: "dev-a".into(),
                folder: "f".into(),
                role: Role::Executor,
                model: "m1".into(),
                effort: Effort::Low,
                permissions: Permissions::Default,
                system: SystemRef {
                    name: "sys".into(),
                    package_version: "1".into(),
                },
                variant: RoleVariant::Executor,
                resumes: None,
                started_by: None,
                connection: None,
            };
            core.record(created_event(&record, project).into_event(0))?;
            for kind in kinds {
                let mut event = created_event(&record, project);
                event.kind = (*kind).into();
                event.data = json!({});
                core.record(event.into_event(0))?;
            }
        }
        let open = |number: &str, project: &str| OpenSession {
            number: number.into(),
            project: project.into(),
            environment: "claude_code".into(),
        };
        assert_eq!(open_sessions(core.events_after(0)), [open("2", "q"), open("10", "p")]);
        Ok(())
    }
}
