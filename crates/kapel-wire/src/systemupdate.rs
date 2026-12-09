//! Brings a recorded default system to the shipped content, with history (R-155, R-012, R-021).

use kapel_core::core::Core;
use kapel_env::change::Actor;
use kapel_journal::{KAPEL_WIDE, Who};
use kapel_model::Role;
use kapel_system::authored::{Step, steps};
use kapel_system::edit::Edit;
use kapel_system::record::Author;
use kapel_system::system::System;
use sha2::{Digest, Sha256};

use crate::systemauthored::{NotApplied, take, word_needed};
use crate::systemwaits::{ITEM_PREFIX, wait_for_element, wait_for_word};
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

/// Like `update_to_shipped`, but a system the program cannot update is offered to the owner as a waiting item,
/// once per shipped package version: an answered or dropped offer is never raised again (R-155, R-021, R-088).
pub fn update_or_offer(core: &mut Core, shipped: &System) -> Result<Update, String> {
    let update = update_to_shipped(core, shipped)?;
    if update == Update::NeedsWord {
        return offer_security_steps(core, shipped);
    }
    let reason = match update {
        Update::NeedsWord => "the shipped default system is newer than the one recorded",
        Update::OwnerChanged => "the shipped default system is newer than your changed system",
        Update::Unchanged | Update::Applied => return Ok(update),
    };
    if update == Update::OwnerChanged {
        let came_from = core.events_after(0).iter().map(|r| r.event()).filter_map(|event| {
            let data = event
                .data
                .as_ref()
                .filter(|data| data["system"] == shipped.name.as_str())?;
            if event.kind == "system_created" && data["shipped"] == true {
                return data["content"]["package"]["version"].as_u64();
            }
            event.who.session.as_deref()?.strip_prefix(SHIPPED)?.parse().ok()
        });
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let stored = store.get(&shipped.name).ok_or("no system")?;
        let same = steps(stored.system(), shipped).map_err(|e| e.to_string())?.is_empty();
        if same || came_from.max() >= Some(u64::from(shipped.version().0)) {
            return Ok(update);
        }
    }
    let number = format!("shipped-{}", shipped.version().0);
    let id = format!("{ITEM_PREFIX}{number}");
    let offered = core.events_after(0).iter().map(|r| r.event()).any(|event| {
        let held = event.data.as_ref().and_then(|data| data["id"].as_str());
        event.kind == "inbox_item_added" && held == Some(id.as_str())
    });
    if !offered {
        let text = serde_json::to_string(shipped).map_err(|e| e.to_string())?;
        wait_for_word(core, &number, &shipped.name, &text, reason)?;
    }
    Ok(update)
}

/// Applies the steps that need no word in one batch and offers each other step as its own item, numbered by its
/// element and the hash of the shipped text, so the package version does not matter (R-155, R-021, R-088).
fn offer_security_steps(core: &mut Core, shipped: &System) -> Result<Update, String> {
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
    let stored = store.get(&shipped.name).ok_or("no system")?;
    let steps = steps(stored.system(), shipped).map_err(|e| e.to_string())?;
    let session = format!("{SHIPPED}{}", shipped.version().0);
    let who = Who {
        role: Role::Center,
        session: Some(session),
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
    let waiting = core
        .batch(|core| {
            let mut waiting = Vec::new();
            for step in steps {
                match take(core, asked, &shipped.name, &step, why) {
                    Ok(()) => {}
                    Err(error) if word_needed(&step, &error).is_some() => waiting.push(step),
                    Err(error) => return Err(NotApplied::from(error)),
                }
            }
            Ok(waiting)
        })
        .map_err(|refused| refused.reason)?;
    let text = serde_json::to_string(shipped).map_err(|e| e.to_string())?;
    for step in waiting {
        let id = match &step {
            Step::Guard { id, .. } | Step::Edit(Edit::RemoveHook { id }) => id.clone(),
            Step::AddGuard(element) => element.id.clone(),
            Step::Edit(Edit::PutHook(hook)) => hook.part.id.clone(),
            Step::Edit(_) => continue,
        };
        let shipped_text = shipped
            .package
            .elements
            .iter()
            .find(|e| e.id == id)
            .map_or(id.as_str(), |e| &e.text);
        let hash = format!("{:x}", Sha256::digest(shipped_text));
        let number = format!("shipped-{id}-{}", &hash[..12]);
        let item = format!("{ITEM_PREFIX}{number}");
        let offered = core.events_after(0).iter().map(|r| r.event()).any(|event| {
            let held = event.data.as_ref().and_then(|data| data["id"].as_str());
            event.kind == "inbox_item_added" && held == Some(item.as_str())
        });
        if !offered {
            let reason = "the shipped default system changes a security element";
            wait_for_element(core, &number, &shipped.name, &id, &text, reason)?;
        }
    }
    Ok(Update::NeedsWord)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::waiting_from_events;
    use crate::systemauthored::apply_authored;
    use crate::systemwaits::answered;
    use crate::testdir::TestDir;
    use crate::word::word_event;
    use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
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

    fn offers(core: &Core) -> usize {
        core.events_after(0)
            .iter()
            .filter(|r| r.event().kind == "inbox_item_added")
            .count()
    }

    #[test]
    fn a_security_update_is_offered_once() -> R {
        let dir = TestDir::new("systemupdate", "offer")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(
            &mut core,
            "system-1",
            None,
            &with_security(1, "old", true, "same").to_string(),
        )?;
        let shipped: System = serde_json::from_value(with_security(2, "new", true, "same"))?;
        assert_eq!(update_or_offer(&mut core, &shipped)?, Update::NeedsWord);
        assert_eq!(update_or_offer(&mut core, &shipped)?, Update::NeedsWord);
        let waiting = waiting_from_events(core.events_after(0));
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0].id.starts_with("system-word/shipped-s-"));
        Ok(())
    }

    #[test]
    fn a_changed_system_is_offered_once() -> R {
        let dir = TestDir::new("systemupdate", "offerowner")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(&mut core, "system-1", None, &file(1, &[("a", "old")]).to_string())?;
        let mine = file(1, &[("a", "mine")]).to_string();
        apply_authored(&mut core, "system-2", Some("default"), &mine)?;
        let shipped: System = serde_json::from_value(file(2, &[("a", "new")]))?;
        assert_eq!(update_or_offer(&mut core, &shipped)?, Update::OwnerChanged);
        assert_eq!(update_or_offer(&mut core, &shipped)?, Update::OwnerChanged);
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }

    #[test]
    fn a_dropped_offer_is_not_raised_again() -> R {
        let dir = TestDir::new("systemupdate", "dropped")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(
            &mut core,
            "system-1",
            None,
            &with_security(1, "old", true, "same").to_string(),
        )?;
        let shipped: System = serde_json::from_value(with_security(2, "new", true, "same"))?;
        update_or_offer(&mut core, &shipped)?;
        let item = waiting_from_events(core.events_after(0))[0].id.clone();
        let subject = Subject {
            project: "kapel".into(),
            target: "default".into(),
        };
        let kind = WordKind::SecurityBan;
        let word = OwnerWord {
            kind,
            text: "no".into(),
            subject,
            at_ms: 7,
            verdict: Some(Verdict::No),
            reason: None,
            plan_change: None,
        };
        core.record(word_event(&word))?;
        answered(&mut core, &item)?;
        assert_eq!(update_or_offer(&mut core, &shipped)?, Update::NeedsWord);
        assert_eq!(offers(&core), 1);
        Ok(())
    }

    #[test]
    fn an_applied_or_unchanged_update_records_no_item() -> R {
        let dir = TestDir::new("systemupdate", "noitem")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(&mut core, "system-1", None, &file(1, &[("a", "old")]).to_string())?;
        let shipped: System = serde_json::from_value(file(2, &[("a", "new")]))?;
        assert_eq!(update_or_offer(&mut core, &shipped)?, Update::Applied);
        assert_eq!(update_or_offer(&mut core, &shipped)?, Update::Unchanged);
        assert_eq!(offers(&core), 0);
        Ok(())
    }

    #[test]
    fn an_owner_changed_system_is_offered_only_for_a_newer_shipped_version() -> R {
        let dir = TestDir::new("systemupdate", "sameversion")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let first: System = serde_json::from_value(file(1, &[("a", "old")]))?;
        let made = kapel_system::shipped::created(first).map_err(|e| format!("{e:?}"))?;
        core.record(made.into_event(0, KAPEL_WIDE))?;
        let mine = file(1, &[("a", "mine")]).to_string();
        apply_authored(&mut core, "system-2", Some("default"), &mine)?;
        let same: System = serde_json::from_value(file(1, &[("a", "new")]))?;
        assert_eq!(update_or_offer(&mut core, &same)?, Update::OwnerChanged);
        assert_eq!(offers(&core), 0);
        let newer: System = serde_json::from_value(file(2, &[("a", "new")]))?;
        update_or_offer(&mut core, &newer)?;
        assert_eq!(offers(&core), 1);
        Ok(())
    }

    fn three(version: u32, a: &str, b: &str, plain: &str) -> Value {
        let mut value = file(version, &[("a", a), ("b", b), ("p", plain)]);
        value["package"]["elements"][0]["class"] = json!("security");
        value["package"]["elements"][1]["class"] = json!("security");
        value
    }

    #[test]
    fn each_changed_security_element_is_offered_by_its_own_text() -> R {
        let dir = TestDir::new("systemupdate", "elements")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(&mut core, "system-1", None, &three(1, "a0", "b0", "p0").to_string())?;
        let shipped: System = serde_json::from_value(three(2, "a1", "b1", "p1"))?;
        assert_eq!(update_or_offer(&mut core, &shipped)?, Update::NeedsWord);
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let texts: Vec<&str> = store
            .get("default")
            .ok_or("no system")?
            .system()
            .package
            .elements
            .iter()
            .map(|e| e.text.as_str())
            .collect();
        assert_eq!(texts, ["a0", "b0", "p1"]);
        let ids: Vec<String> = waiting_from_events(core.events_after(0))
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        assert!(ids[0].starts_with("system-word/shipped-a-") || ids[1].starts_with("system-word/shipped-a-"));
        assert_eq!(update_or_offer(&mut core, &shipped)?, Update::NeedsWord);
        assert_eq!(offers(&core), 2);
        let again: System = serde_json::from_value(three(2, "a2", "b1", "p1"))?;
        assert_eq!(update_or_offer(&mut core, &again)?, Update::NeedsWord);
        assert_eq!(offers(&core), 3);
        Ok(())
    }

    const FOUR: [&str; 4] = [
        "dependency-audit-gate",
        "dependency-audit-skeleton",
        "dependency-age-gate",
        "dependency-age-skeleton",
    ];

    fn four(version: u32, suffix: &str) -> Value {
        let texts: Vec<(&str, String)> = FOUR.iter().map(|id| (*id, format!("{id} {suffix}"))).collect();
        let texts: Vec<(&str, &str)> = texts.iter().map(|(id, text)| (*id, text.as_str())).collect();
        let mut value = file(version, &texts);
        for element in value["package"]["elements"].as_array_mut().into_iter().flatten() {
            element["class"] = json!("security");
        }
        value
    }

    fn say_yes(core: &mut Core, at_ms: u64) -> Result<(), Box<dyn std::error::Error>> {
        let subject = Subject {
            project: "kapel".into(),
            target: "default".into(),
        };
        let word = OwnerWord {
            kind: WordKind::SecurityBan,
            text: "yes".into(),
            subject,
            at_ms,
            verdict: Some(Verdict::Yes),
            reason: None,
            plan_change: None,
        };
        core.record(word_event(&word))?;
        Ok(())
    }

    fn open_items(core: &Core) -> Vec<String> {
        waiting_from_events(core.events_after(0))
            .into_iter()
            .map(|i| i.id)
            .collect()
    }

    fn kinds(core: &Core, kind: &str) -> usize {
        core.events_after(0).iter().filter(|r| r.event().kind == kind).count()
    }

    fn recorded_texts(core: &Core) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let elements = &store.get("default").ok_or("no system")?.system().package.elements;
        Ok(elements.iter().map(|e| e.text.clone()).collect())
    }

    #[test]
    fn four_shipped_security_elements_are_accepted_by_four_yes_answers() -> R {
        let dir = TestDir::new("systemupdate", "fouryes")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(&mut core, "system-1", None, &four(1, "old").to_string())?;
        let shipped: System = serde_json::from_value(four(1, "new"))?;
        assert_eq!(update_or_offer(&mut core, &shipped)?, Update::NeedsWord);
        let items = open_items(&core);
        assert_eq!(items.len(), 4);
        for (at, item) in (1..).zip(&items) {
            say_yes(&mut core, at)?;
            answered(&mut core, item)?;
        }
        let want: Vec<String> = shipped.package.elements.iter().map(|e| e.text.clone()).collect();
        assert_eq!(recorded_texts(&core)?, want);
        assert_eq!(kinds(&core, "system_authored"), 4);
        let before = core.events_after(0).to_vec();
        assert_eq!(update_or_offer(&mut core, &shipped)?, Update::Unchanged);
        assert_eq!(core.events_after(0), before);
        assert_eq!(offers(&core), 4);
        Ok(())
    }

    #[test]
    fn a_reused_word_fails_one_of_four_and_leaves_its_item_open() -> R {
        let dir = TestDir::new("systemupdate", "fourreused")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(&mut core, "system-1", None, &four(1, "old").to_string())?;
        let shipped: System = serde_json::from_value(four(1, "new"))?;
        update_or_offer(&mut core, &shipped)?;
        let items = open_items(&core);
        assert_eq!(items.len(), 4);
        say_yes(&mut core, 1)?;
        answered(&mut core, &items[0])?;
        let Err(reason) = answered(&mut core, &items[1]) else {
            return Err("a reused word was accepted".into());
        };
        assert!(!reason.is_empty());
        for (at, item) in (2..).zip(&items[2..]) {
            say_yes(&mut core, at)?;
            answered(&mut core, item)?;
        }
        let texts = recorded_texts(&core)?;
        assert_eq!(texts[1], "dependency-audit-skeleton old");
        assert_eq!(texts.iter().filter(|t| t.ends_with("new")).count(), 3);
        assert_eq!(kinds(&core, "system_authored"), 3);
        assert_eq!(kinds(&core, "system_session_failed"), 1);
        assert_eq!(kinds(&core, "inbox_item_answered"), 0);
        assert!(open_items(&core).contains(&items[1]));
        Ok(())
    }
}
