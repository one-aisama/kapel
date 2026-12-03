//! A requested new system is created from the file a session wrote, with that session as author (R-011, R-099).

use kapel_core::core::Core;
use kapel_env::change::Actor;
use kapel_journal::{Event, KAPEL_WIDE, Recorded, Who};
use kapel_model::Role;
use kapel_system::record::Author;
use kapel_system::system::System;
use serde::Deserialize;
use serde_json::json;

use crate::base::draft_in;
use crate::systemword::{Asked, create_system};

const REQUESTED: &str = "system_session_requested";

/// What the owner asked a session to write.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Request {
    /// `None` asks for a new system.
    pub system: Option<String>,
}

/// The owner's request for a session that writes a system, with seq 0.
pub fn request_event(system: Option<&str>, instruction: &str) -> Event {
    let data = json!({"system": system, "instruction": instruction});
    draft_in(KAPEL_WIDE, REQUESTED, Role::Owner, None, data)
}

/// The session number that answers the request recorded with this seq.
pub fn session_number(seq: u64) -> String {
    format!("system-{seq}")
}

/// The owner's request that the session of this number answers.
pub fn request_of(events: &[Recorded], number: &str) -> Option<Request> {
    let event = events.iter().map(Recorded::event).find(|e| {
        e.kind == REQUESTED && e.project == KAPEL_WIDE && e.who.role == Role::Owner && session_number(e.seq) == number
    })?;
    serde_json::from_value(event.data.clone()?).ok()
}

/// Creates the written system and returns its name; a refusal records nothing.
/// Rewriting a stored system `name` is not supported yet.
pub fn apply_authored(core: &mut Core, number: &str, name: Option<&str>, text: &str) -> Result<String, String> {
    let written: System = serde_json::from_str(text).map_err(|e| format!("the text is not a system: {e}"))?;
    let who = Who {
        role: Role::Center,
        session: Some(number.to_string()),
        env: None,
        model: None,
    };
    let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
    let asked = Asked {
        project: KAPEL_WIDE,
        actor: &Actor::Center,
        author: &author,
    };
    if let Some(name) = name {
        return Err(format!("rewriting system {name} is not supported yet"));
    }
    let made = written.name.clone();
    create_system(core, asked, written).map_err(|e| format!("{e:?}"))?;
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::systemword::systems_from_journal;
    use crate::testdir::TestDir;
    use serde_json::Value;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn file(name: &str) -> Value {
        json!({
            "name": name, "logic": "build in steps", "plan_template": "template",
            "steps": [], "rules": [], "utilities": [], "hooks": [], "watchers": [], "counters": [],
            "package": {"version": 1, "docs": [], "elements": [{"id": "secrets", "kind": "guard",
                "class": "security", "topic": "secrets", "enabled": true, "text": "no secrets"}]},
        })
    }

    #[test]
    fn a_requested_system_is_created_with_the_session_as_author() -> R {
        let dir = TestDir::new("systemauthored", "create")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let seq = core.record(request_event(None, "a system for docs"))?.event().seq;
        let number = session_number(seq);
        assert_eq!(
            request_of(core.events_after(0), &number),
            Some(Request { system: None })
        );
        assert_eq!(request_of(core.events_after(0), "system-999"), None);
        let other = core.record(request_event(Some("web"), "test first"))?.event().seq;
        let asked = request_of(core.events_after(0), &session_number(other));
        assert_eq!(asked.and_then(|r| r.system).as_deref(), Some("web"));
        let made = apply_authored(&mut core, &number, None, &file("docs").to_string())?;
        let event = core.events_after(other).first().ok_or("no event")?.event();
        assert_eq!((made.as_str(), event.project.as_str()), ("docs", KAPEL_WIDE));
        assert_eq!(event.who.session.as_deref(), Some(number.as_str()));
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let made = store.get("docs").ok_or("no docs")?;
        assert_eq!(made.history()[0].session, number);
        Ok(())
    }

    #[test]
    fn broken_json_is_refused_with_the_place() -> R {
        let dir = TestDir::new("systemauthored", "broken")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let before = core.events_after(0).to_vec();
        let refused = apply_authored(&mut core, "system-1", None, "{\"name\": ");
        assert!(refused.is_err_and(|e| e.contains("line 1 column")));
        assert_eq!(core.events_after(0), before);
        Ok(())
    }
}
