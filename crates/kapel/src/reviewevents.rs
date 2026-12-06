//! The journal events of a review session, so the registry lists it as closed (R-028).

use kapel_sessions::{NewEvent, SessionRecord, created_event};
use serde_json::json;

/// The events of a finished review: the session created, its start, and its result, which closes it.
pub fn review_events(project: &str, record: &SessionRecord, passed: bool, text: &str) -> Vec<NewEvent> {
    let created = created_event(record, project);
    let later = |kind: &str, data| NewEvent {
        kind: kind.into(),
        data,
        ..created.clone()
    };
    let data = json!({"session": record.number, "is_error": false});
    vec![
        created.clone(),
        later("session_init", data),
        later(
            "session_result",
            json!({"session": record.number, "is_error": false, "passed": passed, "result": text}),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::wire_basereview::review_record;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_sessions::{Effort, Registry, SessionState};
    use std::path::Path;

    #[test]
    fn the_registry_lists_the_review_closed_with_the_reviewer_role() -> Result<(), String> {
        let dir = TestDir::new("kapel-reviewevents", "closed").map_err(|e| e.to_string())?;
        let mut core = Core::open(&dir.join("journal.jsonl")).map_err(|e| e.to_string())?;
        let record = review_record(Path::new("."), "review", "m", Effort::Low)?;
        for event in review_events("p", &record, true, "VERDICT: pass") {
            core.record(event.into_event(0)).map_err(|e| e.to_string())?;
        }
        let registry = Registry::from_events(core.events_after(0));
        let entry = registry.get(&record.number).ok_or("the session is not listed")?;
        assert_eq!(entry.record.role, Role::Reviewer);
        assert_eq!(entry.state, Some(SessionState::Finished));
        assert_eq!(registry.list().len(), 1);
        assert!(registry.anomalies().is_empty());
        Ok(())
    }
}
