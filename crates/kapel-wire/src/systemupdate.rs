//! Brings a recorded default system to the shipped content, with history (R-155, R-012, R-021).

use kapel_core::core::Core;
use kapel_env::change::Actor;
use kapel_journal::{KAPEL_WIDE, Who};
use kapel_model::Role;
use kapel_system::authored::steps;
use kapel_system::record::Author;
use kapel_system::system::System;

use crate::systemauthored::{NotApplied, take, word_needed};
use crate::systemword::{Asked, systems_from_journal};

/// The session prefix that marks a change made by the program.
const SHIPPED: &str = "shipped-";

/// What bringing a recorded system to the shipped one did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Update {
    Unchanged,
    Applied,
    /// The owner or a session changed the system: nothing is recorded.
    OwnerChanged,
    /// A step needs the owner's word: nothing is recorded.
    NeedsWord,
}

/// Rewrites the recorded system of the shipped one's name into it; all steps or none are recorded.
pub fn update_to_shipped(core: &mut Core, shipped: &System) -> Result<Update, String> {
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
    let Some(stored) = store.get(&shipped.name).filter(|entry| !entry.is_archived()) else {
        return Ok(Update::Unchanged);
    };
    let by_owner = core.events_after(0).iter().map(|r| r.event()).any(|event| {
        let named = event.data.as_ref().and_then(|data| data["system"].as_str());
        let program = event.who.session.as_deref().is_some_and(|s| s.starts_with(SHIPPED));
        event.kind == "system_changed" && named == Some(shipped.name.as_str()) && !program
    });
    if by_owner {
        return Ok(Update::OwnerChanged);
    }
    let steps = steps(stored.system(), shipped).map_err(|e| e.to_string())?;
    if steps.is_empty() {
        return Ok(Update::Unchanged);
    }
    let who = Who {
        role: Role::Center,
        session: Some(format!("{SHIPPED}{}", shipped.version().0)),
        env: None,
        model: None,
    };
    let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
    let asked = Asked {
        project: KAPEL_WIDE,
        actor: &Actor::Center,
        author: &author,
    };
    let why = "the shipped default system is newer";
    let done = core.batch(|core| {
        for step in &steps {
            if let Err(error) = take(core, asked, &shipped.name, step, why) {
                let needs_word = word_needed(step, &error).is_some();
                let mut refused = NotApplied::from(error);
                refused.needs_word = needs_word;
                return Err(refused);
            }
        }
        Ok(())
    });
    match done {
        Ok(()) => Ok(Update::Applied),
        Err(refused) if refused.needs_word => Ok(Update::NeedsWord),
        Err(refused) => Err(refused.reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::systemauthored::apply_authored;
    use crate::testdir::TestDir;
    use serde_json::{Value, json};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn file(version: u32, texts: &[(&str, &str)]) -> Value {
        let elements: Vec<Value> = texts
            .iter()
            .map(|(id, text)| {
                json!({"id": id, "kind": "rule", "class": "quality", "topic": "other", "enabled": true, "text": text})
            })
            .collect();
        json!({
            "name": "default", "logic": "build in steps", "plan_template": "template",
            "steps": [], "rules": [], "utilities": [], "hooks": [], "watchers": [], "counters": [],
            "package": {"version": version, "docs": [], "elements": elements},
        })
    }

    #[test]
    fn an_older_system_is_brought_to_the_shipped_one_once() -> R {
        let dir = TestDir::new("systemupdate", "apply")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(&mut core, "system-1", None, &file(1, &[("a", "old")]).to_string())?;
        let shipped: System = serde_json::from_value(file(2, &[("a", "new"), ("b", "more")]))?;
        assert_eq!(update_to_shipped(&mut core, &shipped)?, Update::Applied);
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let entry = store.get("default").ok_or("no system")?;
        assert_eq!(entry.system().package.elements, shipped.package.elements);
        let last = entry.history().last().ok_or("no history")?;
        assert!(last.session.starts_with("shipped-"));
        let before = core.events_after(0).to_vec();
        assert_eq!(update_to_shipped(&mut core, &shipped)?, Update::Unchanged);
        assert_eq!(core.events_after(0), before);
        Ok(())
    }

    #[test]
    fn a_change_of_another_session_is_left_alone() -> R {
        let dir = TestDir::new("systemupdate", "owner")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(&mut core, "system-1", None, &file(1, &[("a", "old")]).to_string())?;
        apply_authored(
            &mut core,
            "system-2",
            Some("default"),
            &file(1, &[("a", "mine")]).to_string(),
        )?;
        let shipped: System = serde_json::from_value(file(2, &[("a", "new")]))?;
        let before = core.events_after(0).to_vec();
        assert_eq!(update_to_shipped(&mut core, &shipped)?, Update::OwnerChanged);
        assert_eq!(core.events_after(0), before);
        Ok(())
    }

    fn with_security(version: u32, text: &str, enabled: bool, other: &str) -> Value {
        let mut value = file(version, &[("q", other), ("s", text)]);
        value["package"]["elements"][1]["class"] = json!("security");
        value["package"]["elements"][1]["enabled"] = json!(enabled);
        value
    }

    #[test]
    fn a_changed_security_text_needs_the_word_and_records_nothing() -> R {
        let dir = TestDir::new("systemupdate", "sectext")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let old = with_security(1, "old", true, "same").to_string();
        apply_authored(&mut core, "system-1", None, &old)?;
        let shipped: System = serde_json::from_value(with_security(2, "new", true, "changed too"))?;
        let before = core.events_after(0).to_vec();
        let bytes = std::fs::read(&path)?;
        assert_eq!(update_to_shipped(&mut core, &shipped)?, Update::NeedsWord);
        assert_eq!(core.events_after(0), before);
        assert_eq!(std::fs::read(&path)?, bytes);
        Ok(())
    }

    #[test]
    fn a_security_flag_that_differs_needs_the_word_and_records_nothing() -> R {
        let dir = TestDir::new("systemupdate", "secflag")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let old = with_security(1, "same", true, "old").to_string();
        apply_authored(&mut core, "system-1", None, &old)?;
        let shipped: System = serde_json::from_value(with_security(2, "same", false, "new"))?;
        let before = core.events_after(0).to_vec();
        let bytes = std::fs::read(&path)?;
        assert_eq!(update_to_shipped(&mut core, &shipped)?, Update::NeedsWord);
        assert_eq!(core.events_after(0), before);
        assert_eq!(std::fs::read(&path)?, bytes);
        Ok(())
    }
}
