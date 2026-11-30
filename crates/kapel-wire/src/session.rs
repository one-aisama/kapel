//! Wiring of the session list to the journal.

use kapel_claude::Incoming;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_sessions::{SessionRecord, created_event, map_incoming};

/// Records the creation of a session; the session record is the event's data.
pub fn record_created(core: &mut Core, rec: &SessionRecord, project: &str) -> Result<Recorded, CoreError> {
    let event = created_event(rec, project).into_event(core.next_seq()?);
    core.append(event).cloned()
}

/// Records the events of one stream item in order; an item that maps to nothing records nothing.
pub fn record_incoming(
    core: &mut Core,
    rec: &SessionRecord,
    project: &str,
    incoming: &Incoming,
) -> Result<Vec<Recorded>, CoreError> {
    let mut out = Vec::new();
    for new in map_incoming(rec, project, incoming) {
        let event = new.into_event(core.next_seq()?);
        out.push(core.append(event)?.clone());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_model::Role;
    use kapel_sessions::{Effort, Permissions, Registry, RoleVariant, SessionState, SystemRef};
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn rec() -> SessionRecord {
        SessionRecord {
            number: "S-1".into(),
            device: "dev-a".into(),
            folder: "f".into(),
            role: Role::Executor,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
        }
    }

    fn incoming(v: serde_json::Value) -> Incoming {
        kapel_claude::parse_line(&v.to_string()).unwrap_or(Incoming::Other(serde_json::Value::Null))
    }

    #[test]
    fn created_and_stream_events_give_the_implied_state() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-wire-session-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let rec = rec();
        record_created(&mut core, &rec, "p")?;
        let items = [
            json!({"type": "system", "subtype": "init", "model": "m", "capabilities": ["a"]}),
            json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls"}}}),
            json!({"type": "result", "subtype": "success", "is_error": false}),
        ];
        for item in items {
            assert_eq!(record_incoming(&mut core, &rec, "p", &incoming(item))?.len(), 1);
        }
        let kinds: Vec<&str> = core.events_after(0).iter().map(|r| r.event().kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "core_started",
                "session_created",
                "session_init",
                "permission_request",
                "session_result"
            ]
        );
        let registry = Registry::from_events(core.events_after(0));
        let entry = registry.get("S-1").ok_or("session missing")?;
        assert_eq!(entry.project, "p");
        assert_eq!(entry.state, Some(SessionState::WaitingPermission));
        assert_eq!(registry.list().len(), 1);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn other_incoming_records_nothing() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-wire-session-other-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let out = record_incoming(&mut core, &rec(), "p", &Incoming::Other(json!({"x": 1})))?;
        assert!(out.is_empty());
        assert_eq!(core.events_after(0).len(), 1);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
