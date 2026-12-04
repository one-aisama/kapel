//! A system file written by a session is applied to the journal with that session as author (R-011, R-136).

use kapel_core::core::{Core, CoreError};
use kapel_env::change::Actor;
use kapel_env::class::Element;
use kapel_env::package::PackageError;
use kapel_journal::{Event, KAPEL_WIDE, Recorded, Who};
use kapel_model::Role;
use kapel_system::authored::{Step, steps};
use kapel_system::record::Author;
use kapel_system::system::System;
use serde::Deserialize;
use serde_json::json;

use crate::base::draft_in;
use crate::systemword::{
    Asked, LiveError, change_system, change_system_guard, create_system, record_checked, systems_from_journal,
};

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

struct Refused(String);

impl From<CoreError> for Refused {
    fn from(error: CoreError) -> Self {
        Self(format!("{error:?}"))
    }
}

impl From<LiveError> for Refused {
    fn from(error: LiveError) -> Self {
        Self(format!("{error:?}"))
    }
}

/// Creates the written system, or rewrites the stored system `name` into it; a refusal records nothing.
/// Returns the name of the system.
pub fn apply_authored(core: &mut Core, number: &str, name: Option<&str>, text: &str) -> Result<String, String> {
    let written: System = serde_json::from_str(text).map_err(|e| format!("the text is not a system: {e}"))?;
    written.package.validate().map_err(|error| match error {
        PackageError::NoElements => "the package is invalid: a system needs at least one package element".to_string(),
        other => format!("the package is invalid: {other:?}"),
    })?;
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
    let Some(name) = name else {
        let made = written.name.clone();
        create_system(core, asked, written).map_err(|e| format!("{e:?}"))?;
        return Ok(made);
    };
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
    let stored = store.get(name).ok_or_else(|| format!("there is no system {name}"))?;
    let steps = steps(stored.system(), &written).map_err(|e| e.to_string())?;
    if steps.is_empty() {
        return Err(format!("nothing changed in system {name}"));
    }
    let why = format!("rewritten by session {number}");
    let applied = core.batch(|core| {
        for step in steps {
            match step {
                Step::Edit(edit) => change_system(core, asked, name, &edit, &why)?,
                Step::Guard { id, change } => change_system_guard(core, asked, name, &id, change, &why)?,
                Step::AddGuard(element) => add_system_guard(core, asked, name, element, &why)?,
            }
        }
        Ok::<_, Refused>(())
    });
    applied.map_err(|refused| refused.0)?;
    Ok(name.to_string())
}

/// Adds a guard or check to the named system and records it.
fn add_system_guard(core: &mut Core, asked: Asked, name: &str, element: Element, why: &str) -> Result<(), LiveError> {
    record_checked(core, asked.project, asked.actor, name, |store| {
        let made = store.add_guard(name, element, why, asked.author);
        made.map_err(LiveError::Guard)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn a_rewrite_changes_only_its_system_and_a_refused_one_records_nothing() -> R {
        let dir = TestDir::new("systemauthored", "change")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for name in ["web", "cli"] {
            apply_authored(&mut core, "system-1", None, &file(name).to_string())?;
        }
        let mut became = file("web");
        became["logic"] = json!("test first");
        became["package"]["elements"][0]["enabled"] = json!(false);
        let before = core.events_after(0).to_vec();
        let refused = apply_authored(&mut core, "system-2", Some("web"), &became.to_string());
        assert!(refused.is_err_and(|e| e.contains("OwnerWordRequired")));
        assert_eq!(core.events_after(0), before);
        became["package"]["elements"][0]["enabled"] = json!(true);
        let mut added = became["package"]["elements"][0].clone();
        added["id"] = json!("more");
        became["package"]["elements"] = json!([became["package"]["elements"][0], added]);
        apply_authored(&mut core, "system-2", Some("web"), &became.to_string())?;
        let written = &core.events_after(0)[before.len()..];
        assert!(written.iter().all(|r| {
            let event = r.event();
            let why = event.data.as_ref().and_then(|data| data["why"].as_str());
            event.who.session.as_deref() == Some("system-2") && why == Some("rewritten by session system-2")
        }));
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let web = store.get("web").ok_or("no web")?.system();
        assert_eq!((web.logic.as_str(), web.package.elements.len()), ("test first", 2));
        let cli = store.get("cli").ok_or("no cli")?.system();
        assert_eq!(serde_json::to_value(cli)?, file("cli"));
        let before = core.events_after(0).to_vec();
        let same = apply_authored(&mut core, "system-3", Some("web"), &serde_json::to_string(web)?);
        assert!(same.is_err_and(|e| e.contains("nothing changed")));
        assert_eq!(core.events_after(0), before);
        Ok(())
    }

    #[test]
    fn an_empty_package_is_refused_for_a_new_system_and_a_rewrite() -> R {
        let dir = TestDir::new("systemauthored", "empty")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(&mut core, "system-1", None, &file("web").to_string())?;
        let before = core.events_after(0).to_vec();
        for (name, written) in [(None, "docs"), (Some("web"), "web")] {
            let mut empty = file(written);
            empty["logic"] = json!("test first");
            empty["package"]["elements"] = json!([]);
            let refused = apply_authored(&mut core, "system-2", name, &empty.to_string());
            assert!(refused.is_err_and(|e| e.contains("a system needs at least one package element")));
            assert_eq!(core.events_after(0), before);
        }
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
