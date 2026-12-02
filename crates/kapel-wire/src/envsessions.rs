//! Open sessions of the journal, as holders of an environment (R-138, R-130).

use kapel_journal::Recorded;
use kapel_sessions::Registry;
use kapel_system::connection::Connections;
use kapel_system::envuse::OpenSession;
use kapel_system::feed::Harness;

/// Every session that is created and not started, or in a state that is not terminal, in list order.
/// The environment each one holds is the harness of the connection its record names (R-140).
pub fn open_sessions(events: &[Recorded]) -> Vec<OpenSession> {
    let connections = Connections::from_events(events);
    Registry::from_events(events)
        .list()
        .into_iter()
        .filter(|entry| entry.state.is_none_or(|state| !state.is_terminal()))
        .map(|entry| OpenSession {
            number: entry.record.number.clone(),
            project: entry.project.clone(),
            environment: harness_of(&connections, entry.record.connection.as_deref()),
        })
        .collect()
}

/// The harness of the named connection. Journals before R-140 name no connection: with no name,
/// or one no connection has, it is Claude Code (R-130).
pub(crate) fn harness_of(connections: &Connections, name: Option<&str>) -> String {
    let named = name.and_then(|name| connections.get(name));
    named.map_or_else(|| Harness::ClaudeCode.name().into(), |c| c.harness.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef, created_event};
    use kapel_system::connection::{Connection, added_event};
    use serde_json::json;

    fn session_record(number: &str, connection: Option<&str>) -> SessionRecord {
        SessionRecord {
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
            connection: connection.map(str::to_string),
        }
    }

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
            let record = session_record(number, None);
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

    #[test]
    fn a_session_holds_the_harness_of_the_connection_its_record_names() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("envsessions", "connection")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        core.record(added_event(&Connection {
            name: "conn-a".into(),
            harness: "other".into(),
            login: "work".into(),
            device: "dev-a".into(),
        }))?;
        let table = [
            ("1", Some("conn-a"), "other"),
            ("2", Some("conn-z"), "claude_code"),
            ("3", None, "claude_code"),
        ];
        for (number, connection, _) in table {
            let record = session_record(number, connection);
            core.record(created_event(&record, "p").into_event(0))?;
        }
        let held = open_sessions(core.events_after(0)).into_iter();
        let held: Vec<(String, String)> = held.map(|open| (open.number, open.environment)).collect();
        assert_eq!(held, table.map(|(number, _, harness)| (number.into(), harness.into())));
        Ok(())
    }
}
