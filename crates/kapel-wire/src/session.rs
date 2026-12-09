//! Wiring of the session list to the journal.

use kapel_claude::Incoming;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_sessions::{Registry, SessionRecord, created_event, map_incoming};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// The registry folded so far for one journal, with the marks that tell the journal is still the same.
struct Folded {
    registry: Registry,
    count: usize,
    first: Recorded,
    last: Recorded,
}

static CACHE: Mutex<Option<HashMap<PathBuf, Folded>>> = Mutex::new(None);

/// Records the creation of a session; the session record is the event's data.
pub fn record_created(core: &mut Core, rec: &SessionRecord, project: &str) -> Result<Recorded, CoreError> {
    let event = created_event(rec, project).into_event(core.next_seq()?);
    core.append(event).cloned()
}

/// Records the creation of the session of a line; the event names the unit the session was given.
pub fn record_created_for(
    core: &mut Core,
    rec: &SessionRecord,
    project: &str,
    unit: &str,
) -> Result<Recorded, CoreError> {
    let mut event = created_event(rec, project).into_event(core.next_seq()?);
    event.unit = Some(unit.into());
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

/// Records that the permission request of the session was answered; the data holds no answer text.
pub fn record_permission_answered(core: &mut Core, rec: &SessionRecord, project: &str) -> Result<Recorded, CoreError> {
    let mut new = created_event(rec, project);
    new.kind = "permission_answered".into();
    new.data = serde_json::json!({"session": rec.number, "device": rec.device});
    if let (Some(connection), Some(o)) = (&rec.connection, new.data.as_object_mut()) {
        o.insert("connection".into(), connection.clone().into());
    }
    let event = new.into_event(core.next_seq()?);
    core.append(event).cloned()
}

/// The session registry as the journal of the core implies it.
/// The registry is kept per journal path and only the events recorded since the last call are folded;
/// a journal that is shorter or differs at the first or last folded place is folded again whole.
pub fn registry_of(core: &Core) -> Registry {
    let events = core.events_after(0);
    let (Some(first), Some(last)) = (events.first(), events.last()) else {
        return Registry::default();
    };
    let mut guard = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let cache = guard.get_or_insert_with(HashMap::new);
    if let Some(folded) = cache.get_mut(core.path()) {
        let same = events.len() >= folded.count
            && events.first() == Some(&folded.first)
            && events.get(folded.count - 1) == Some(&folded.last);
        if same {
            for recorded in &events[folded.count..] {
                folded.registry.apply(recorded);
            }
            folded.count = events.len();
            folded.last = last.clone();
            return folded.registry.clone();
        }
    }
    let registry = Registry::from_events(events);
    let folded = Folded {
        registry: registry.clone(),
        count: events.len(),
        first: first.clone(),
        last: last.clone(),
    };
    cache.insert(core.path().to_path_buf(), folded);
    registry
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_model::Role;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionState, SystemRef};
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
            started_by: None,
            connection: None,
        }
    }

    fn incoming(v: serde_json::Value) -> Incoming {
        kapel_claude::parse_line(&v.to_string()).unwrap_or(Incoming::Other(serde_json::Value::Null))
    }

    #[test]
    fn created_and_stream_events_give_the_implied_state() -> R {
        let dir = TestDir::new("session", "created")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let rec = rec();
        record_created(&mut core, &rec, "p")?;
        let items = [
            json!({"type": "system", "subtype": "init", "model": "m", "capabilities": ["a"]}),
            json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "ls"}}}),
            json!({"type": "result", "subtype": "success", "is_error": false}),
        ];
        for (item, count) in items.into_iter().zip([3, 1, 1]) {
            assert_eq!(record_incoming(&mut core, &rec, "p", &incoming(item))?.len(), count);
        }
        let kinds: Vec<&str> = core.events_after(0).iter().map(|r| r.event().kind.as_str()).collect();
        assert_eq!(
            kinds,
            [
                "core_started",
                "session_created",
                "session_init",
                "session_started",
                "rules_loaded",
                "permission_request",
                "session_result"
            ]
        );
        let registry = Registry::from_events(core.events_after(0));
        let entry = registry.get("S-1").ok_or("session missing")?;
        assert_eq!(entry.project, "p");
        assert_eq!(entry.state, Some(SessionState::WaitingPermission));
        assert_eq!(registry.list().len(), 1);
        Ok(())
    }

    #[test]
    fn other_incoming_records_nothing() -> R {
        let dir = TestDir::new("session", "other")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let out = record_incoming(&mut core, &rec(), "p", &Incoming::Other(json!({"x": 1})))?;
        assert!(out.is_empty());
        assert_eq!(core.events_after(0).len(), 1);
        Ok(())
    }

    #[test]
    fn permission_answer_moves_the_state_and_the_registry_survives_a_restart() -> R {
        let dir = TestDir::new("session", "restart")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let mut rec = rec();
        rec.connection = Some("conn-a".into());
        record_created(&mut core, &rec, "p")?;
        let init = json!({"type": "system", "subtype": "init", "model": "m", "capabilities": ["a"]});
        record_incoming(&mut core, &rec, "p", &incoming(init))?;
        let ask = json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {}}});
        record_incoming(&mut core, &rec, "p", &incoming(ask))?;
        assert_eq!(
            registry_of(&core).get("S-1").ok_or("missing")?.state,
            Some(SessionState::WaitingPermission)
        );
        let answered = record_permission_answered(&mut core, &rec, "p")?;
        let data = answered.event().data.as_ref().ok_or("no data")?;
        assert_eq!(data["connection"], "conn-a");
        let before = registry_of(&core);
        let entry = before.get("S-1").ok_or("missing")?;
        assert_eq!(entry.state, Some(SessionState::Working));
        assert_eq!(
            entry.history,
            [
                SessionState::Working,
                SessionState::WaitingPermission,
                SessionState::Working
            ]
        );
        drop(core);
        let reopened = registry_of(&Core::open(&path)?);
        assert_eq!(before.list(), reopened.list());
        Ok(())
    }

    fn same(a: &Registry, b: &Registry) -> bool {
        a.list() == b.list() && a.anomalies() == b.anomalies()
    }

    #[test]
    fn a_cached_call_after_more_events_equals_the_whole_fold() -> R {
        let dir = TestDir::new("session", "cached")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &rec(), "p")?;
        let first = registry_of(&core);
        assert!(same(&first, &Registry::from_events(core.events_after(0))));
        let init = json!({"type": "system", "subtype": "init", "model": "m", "capabilities": ["a"]});
        record_incoming(&mut core, &rec(), "p", &incoming(init))?;
        let second = registry_of(&core);
        assert!(same(&second, &Registry::from_events(core.events_after(0))));
        assert_ne!(first.list(), second.list());
        Ok(())
    }

    #[test]
    fn a_rolled_back_batch_does_not_leave_its_session_in_the_next_call() -> R {
        let dir = TestDir::new("session", "rollback")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &rec(), "p")?;
        registry_of(&core);
        let failed: Result<(), CoreError> = core.batch(|c| {
            let mut other = rec();
            other.number = "S-2".into();
            record_created(c, &other, "p")?;
            registry_of(c);
            Err(CoreError::BatchAborted)
        });
        assert!(failed.is_err());
        let after = registry_of(&core);
        assert!(after.get("S-2").is_none());
        assert!(same(&after, &Registry::from_events(core.events_after(0))));
        Ok(())
    }

    #[test]
    fn cores_at_different_paths_do_not_share_an_entry() -> R {
        let dir = TestDir::new("session", "paths")?;
        let mut a = Core::open(&dir.join("a.jsonl"))?;
        let mut b = Core::open(&dir.join("b.jsonl"))?;
        record_created(&mut a, &rec(), "p")?;
        let mut other = rec();
        other.number = "S-7".into();
        record_created(&mut b, &other, "q")?;
        record_created(&mut b, &rec(), "q")?;
        assert!(registry_of(&a).get("S-7").is_none());
        assert!(registry_of(&b).get("S-7").is_some());
        assert!(registry_of(&a).get("S-1").is_some());
        assert!(same(&registry_of(&b), &Registry::from_events(b.events_after(0))));
        Ok(())
    }
}
