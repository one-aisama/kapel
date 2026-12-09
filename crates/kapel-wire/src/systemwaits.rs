//! A system change that needs the owner's word waits as a notification (R-088, R-021, R-017).

use kapel_core::core::{Core, CoreError};
use kapel_journal::{KAPEL_WIDE, Recorded};
use kapel_model::Role;
use kapel_word::{InboxItem, InboxKind, OwnerWord, Verdict, WordKind};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::base::draft_in;
use crate::inbox::record_item;
use crate::systemauthored::{NotApplied, apply_by_word, apply_element_by_word};
use crate::systemword::systems_from_journal;

/// The id of a waiting item is this prefix and the session number.
pub const ITEM_PREFIX: &str = "system-word/";
const WAITS: &str = "system_change_waits_word";
/// The project of the owner's words about systems.
const WORD_PROJECT: &str = "kapel";
const AUTHORED: &str = "system_authored";
const FAILED: &str = "system_session_failed";

/// The data of the record of a waiting change.
#[derive(Deserialize)]
struct Waiting {
    system: String,
    version: u32,
    text: String,
    #[serde(default)]
    element: Option<String>,
}

/// Records the change the session `number` wrote for `system` as waiting, with its inbox item, in one batch;
/// an unknown system records nothing.
pub fn wait_for_word(core: &mut Core, number: &str, system: &str, text: &str, reason: &str) -> Result<(), String> {
    wait(core, number, system, None, text, reason)
}

/// `wait_for_word` for one element of the system: a yes applies only that element, by its own word.
pub fn wait_for_element(
    core: &mut Core,
    number: &str,
    system: &str,
    element_id: &str,
    text: &str,
    reason: &str,
) -> Result<(), String> {
    wait(core, number, system, Some(element_id), text, reason)
}

fn wait(
    core: &mut Core,
    number: &str,
    system: &str,
    element: Option<&str>,
    text: &str,
    reason: &str,
) -> Result<(), String> {
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
    let stored = store
        .get(system)
        .ok_or_else(|| format!("there is no system {system}"))?;
    let version = stored.system().version().0;
    let mut data = json!({"session": number, "system": system, "version": version, "text": text});
    let mut title = format!("System {system} waits for your word: {reason}");
    if let Some(element) = element {
        data["element"] = json!(element);
        title = format!("System {system} waits for your word on {element}: {reason}");
    }
    let id = format!("{ITEM_PREFIX}{number}");
    let kind = InboxKind::SecurityLoosening;
    let item = InboxItem::new(&id, WORD_PROJECT, kind, &title, system).map_err(|e| format!("{e:?}"))?;
    let recorded = core.batch(|core| {
        core.record(draft_in(KAPEL_WIDE, WAITS, Role::Program, None, data))?;
        record_item(core, &item)
    });
    recorded.map_err(|e: CoreError| format!("{e:?}"))
}

/// Settles the waiting change named by the item id by the owner's latest security answer about its system: a yes
/// applies it, a no drops it. A yes that cannot be applied is recorded as a failure and returned as the error.
/// Without a waiting change or an answer it is an error and records nothing (R-021, R-088).
pub fn answered(core: &mut Core, item_id: &str) -> Result<(), String> {
    let number = item_id
        .strip_prefix(ITEM_PREFIX)
        .ok_or_else(|| format!("{item_id} is not a waiting system change"))?;
    let (since, waiting) =
        waiting_of(core.events_after(0), number).ok_or_else(|| format!("no system change of {number} waits"))?;
    let system = waiting.system.as_str();
    let (seq, verdict) = answer_about(core.events_after(since), system)
        .ok_or_else(|| format!("the owner has not answered about system {system}"))?;
    let refused = match verdict {
        Verdict::No => None,
        Verdict::Yes => apply_waiting(core, number, &waiting, &format!("J-{seq}")).err(),
    };
    if verdict == Verdict::Yes && refused.is_none() {
        return Ok(());
    }
    let reason = refused.clone().unwrap_or_else(|| "the owner said no".to_string());
    let data = json!({"session": number, "reason": reason});
    record_program(core, FAILED, data).map_err(|e| format!("{e:?}"))?;
    refused.map_or(Ok(()), Err)
}

/// The latest waiting change of the session with the seq of its record, unless it is already settled.
fn waiting_of(events: &[Recorded], number: &str) -> Option<(u64, Waiting)> {
    let last = events.iter().map(Recorded::event).rfind(|e| {
        let ours = e.data.as_ref().and_then(|data| data["session"].as_str()) == Some(number);
        ours && e.project == KAPEL_WIDE && [WAITS, AUTHORED, FAILED].contains(&e.kind.as_str())
    })?;
    let data = last.data.clone().filter(|_| last.kind == WAITS)?;
    Some((last.seq, serde_json::from_value(data).ok()?))
}

/// The seq and verdict of the owner's latest security yes or no about the system.
fn answer_about(events: &[Recorded], system: &str) -> Option<(u64, Verdict)> {
    events.iter().map(Recorded::event).rev().find_map(|e| {
        if e.kind != "owner_word" || e.who.role != Role::Owner {
            return None;
        }
        let word: OwnerWord = serde_json::from_value(e.data.clone()?).ok()?;
        let security = matches!(word.kind, WordKind::SecurityBan | WordKind::SecurityClassChange);
        let about = word.subject.project == WORD_PROJECT && word.subject.target == system;
        Some((e.seq, word.verdict.filter(|_| security && about)?))
    })
}

/// Applies the waiting text by the word and records it as authored, in one batch; a stale text is refused.
fn apply_waiting(core: &mut Core, number: &str, waiting: &Waiting, word: &str) -> Result<(), String> {
    let system = waiting.system.as_str();
    if let Some(element) = &waiting.element {
        return core
            .batch(|core| {
                apply_element_by_word(core, number, system, &waiting.text, element, word)?;
                let data = json!({"session": number, "system": system});
                record_program(core, AUTHORED, data)?;
                Ok(())
            })
            .map_err(|e: NotApplied| e.reason);
    }
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
    let stored = store
        .get(system)
        .ok_or_else(|| format!("there is no system {system}"))?;
    if stored.system().version().0 != waiting.version {
        return Err(format!("the text is stale: system {system} changed while it waited"));
    }
    core.batch(|core| {
        apply_by_word(core, number, system, &waiting.text, word)?;
        let data = json!({"session": number, "system": system});
        record_program(core, AUTHORED, data)?;
        Ok(())
    })
    .map_err(|e: NotApplied| e.reason)
}

/// Records a Kapel-wide event of the program.
fn record_program(core: &mut Core, kind: &str, data: Value) -> Result<(), CoreError> {
    core.record(draft_in(KAPEL_WIDE, kind, Role::Program, None, data))
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::waiting_from_events;
    use crate::systemauthored::apply_authored;
    use crate::testdir::TestDir;
    use crate::word::word_event;
    use kapel_word::Subject;

    type R = Result<(), Box<dyn std::error::Error>>;
    const ITEM: &str = "system-word/system-2";

    fn file(enabled: bool) -> Value {
        json!({
            "name": "web", "logic": "build in steps", "plan_template": "template",
            "steps": [], "rules": [], "utilities": [], "hooks": [], "watchers": [], "counters": [],
            "package": {"version": 3, "docs": [], "elements": [{"id": "secrets", "kind": "guard",
                "class": "security", "topic": "secrets", "enabled": enabled, "text": "no secrets"}]},
        })
    }

    /// A journal where session system-2 waits for the word to switch the element of "web" off.
    fn waits(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemwaits", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(&mut core, "system-1", None, &file(true).to_string())?;
        wait_for_word(
            &mut core,
            "system-2",
            "web",
            &file(false).to_string(),
            "secrets goes off",
        )?;
        Ok((dir, core))
    }

    fn say(core: &mut Core, kind: WordKind, verdict: Verdict) -> Result<(), CoreError> {
        let subject = Subject {
            project: "kapel".into(),
            target: "web".into(),
        };
        let word = OwnerWord {
            kind,
            text: "answer".into(),
            subject,
            at_ms: 7,
            verdict: Some(verdict),
            reason: None,
            plan_change: None,
        };
        core.record(word_event(&word)).map(drop)
    }

    fn enabled(core: &Core) -> Result<bool, Box<dyn std::error::Error>> {
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        Ok(store.get("web").ok_or("no web")?.system().package.elements[0].enabled)
    }

    fn last(core: &Core) -> Result<(&str, Option<Value>), &'static str> {
        let event = core.events_after(0).last().ok_or("no event")?.event();
        Ok((event.kind.as_str(), event.data.clone()))
    }

    #[test]
    fn a_yes_applies_the_switched_off_element_once() -> R {
        let (_dir, mut core) = waits("yes")?;
        let before = core.events_after(0).to_vec();
        let silent = answered(&mut core, ITEM);
        assert_eq!(silent, Err("the owner has not answered about system web".to_string()));
        assert_eq!(core.events_after(0), before);
        say(&mut core, WordKind::SecurityBan, Verdict::Yes)?;
        answered(&mut core, ITEM)?;
        assert!(!enabled(&core)?);
        let data = json!({"session": "system-2", "system": "web"});
        assert_eq!(last(&core)?, (AUTHORED, Some(data)));
        let before = core.events_after(0).to_vec();
        let again = answered(&mut core, ITEM);
        assert_eq!(again, Err("no system change of system-2 waits".to_string()));
        assert_eq!(core.events_after(0), before);
        Ok(())
    }

    #[test]
    fn a_no_records_the_failure_with_the_reason_and_leaves_the_system() -> R {
        let (_dir, mut core) = waits("no")?;
        say(&mut core, WordKind::SecurityBan, Verdict::No)?;
        let before = core.events_after(0).to_vec();
        answered(&mut core, ITEM)?;
        assert!(enabled(&core)?);
        assert_eq!(core.events_after(0).len(), before.len() + 1);
        let data = json!({"session": "system-2", "reason": "the owner said no"});
        assert_eq!(last(&core)?, (FAILED, Some(data)));
        Ok(())
    }

    #[test]
    fn a_no_of_another_kind_settles_nothing_and_a_class_change_yes_still_answers() -> R {
        let (_dir, mut core) = waits("kind")?;
        say(&mut core, WordKind::PlanItem, Verdict::No)?;
        let before = core.events_after(0).to_vec();
        let other = answered(&mut core, ITEM);
        assert_eq!(other, Err("the owner has not answered about system web".to_string()));
        assert_eq!(core.events_after(0), before);
        say(&mut core, WordKind::SecurityClassChange, Verdict::Yes)?;
        answered(&mut core, ITEM)?;
        assert!(!enabled(&core)?);
        Ok(())
    }

    #[test]
    fn a_yes_after_the_system_changed_records_a_stale_failure_and_does_not_overwrite() -> R {
        let (_dir, mut core) = waits("stale")?;
        let mut between = file(true);
        between["logic"] = json!("build in small steps");
        apply_authored(&mut core, "system-3", Some("web"), &between.to_string())?;
        say(&mut core, WordKind::SecurityBan, Verdict::Yes)?;
        let before = core.events_after(0).to_vec();
        let reason = "the text is stale: system web changed while it waited";
        assert_eq!(answered(&mut core, ITEM), Err(reason.to_string()));
        assert_eq!(core.events_after(0).len(), before.len() + 1);
        let data = json!({"session": "system-2", "reason": reason});
        assert_eq!(last(&core)?, (FAILED, Some(data)));
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let system = store.get("web").ok_or("no web")?.system();
        assert_eq!(system.logic, "build in small steps");
        assert!(system.package.elements[0].enabled);
        Ok(())
    }

    #[test]
    fn a_waiting_change_is_recorded_with_its_item_and_an_unknown_system_records_nothing()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemwaits", "wait")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let file = json!({
            "name": "web", "logic": "build in steps", "plan_template": "template",
            "steps": [], "rules": [], "utilities": [], "hooks": [], "watchers": [], "counters": [],
            "package": {"version": 3, "docs": [], "elements": [{"id": "secrets", "kind": "guard",
                "class": "security", "topic": "secrets", "enabled": true, "text": "no secrets"}]},
        });
        apply_authored(&mut core, "system-1", None, &file.to_string())?;
        let before = core.events_after(0).to_vec();
        let unknown = wait_for_word(&mut core, "system-2", "docs", "new text", "why");
        assert_eq!(unknown, Err("there is no system docs".to_string()));
        assert_eq!(core.events_after(0), before);
        wait_for_word(&mut core, "system-2", "web", "new text", "secrets goes off")?;
        let reopened = Core::open(&path)?;
        let events = reopened.events_after(0);
        // The last record is the start of the reopened program.
        let [waits, added, _] = &events[before.len()..] else {
            return Err("not two records".into());
        };
        let waits = waits.event();
        assert_eq!((waits.kind.as_str(), waits.project.as_str()), (WAITS, KAPEL_WIDE));
        assert_eq!(waits.who.role, Role::Program);
        let data = json!({"session": "system-2", "system": "web", "version": 3, "text": "new text"});
        assert_eq!(waits.data, Some(data));
        let subject = added.event().data.as_ref().and_then(|data| data["subject"].as_str());
        assert_eq!(subject, Some("web"));
        let waiting = waiting_from_events(events);
        let [item] = waiting.as_slice() else {
            return Err("not one waiting item".into());
        };
        assert_eq!(
            (item.id.as_str(), item.project.as_str(), item.kind.as_str()),
            ("system-word/system-2", "kapel", "security_loosening")
        );
        assert_eq!(item.title, "System web waits for your word: secrets goes off");
        Ok(())
    }

    fn two_elements(enabled: bool) -> Value {
        let mut value = file(enabled);
        let second = json!({"id": "more", "kind": "guard", "class": "security", "topic": "other",
            "enabled": enabled, "text": "more"});
        value["package"]["elements"] = json!([value["package"]["elements"][0].clone(), second]);
        value
    }

    fn flags(core: &Core) -> Result<Vec<bool>, Box<dyn std::error::Error>> {
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let elements = &store.get("web").ok_or("no web")?.system().package.elements;
        Ok(elements.iter().map(|e| e.enabled).collect())
    }

    fn element_waits(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemwaits", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(&mut core, "system-1", None, &two_elements(true).to_string())?;
        let off = two_elements(false).to_string();
        wait_for_element(&mut core, "system-2", "web", "secrets", &off, "secrets goes off")?;
        wait_for_element(&mut core, "system-3", "web", "more", &off, "more goes off")?;
        Ok((dir, core))
    }

    #[test]
    fn two_element_waits_are_answered_in_turn_by_two_words() -> R {
        let (_dir, mut core) = element_waits("elements")?;
        let titled = waiting_from_events(core.events_after(0));
        let titles: Vec<&str> = titled.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles[0], "System web waits for your word on secrets: secrets goes off");
        say(&mut core, WordKind::SecurityBan, Verdict::Yes)?;
        answered(&mut core, ITEM)?;
        assert_eq!(flags(&core)?, vec![false, true]);
        say(&mut core, WordKind::SecurityBan, Verdict::Yes)?;
        answered(&mut core, "system-word/system-3")?;
        assert_eq!(flags(&core)?, vec![false, false]);
        Ok(())
    }

    #[test]
    fn a_word_cited_twice_fails_with_the_reason_and_leaves_the_item_open() -> R {
        let (_dir, mut core) = element_waits("twice")?;
        say(&mut core, WordKind::SecurityBan, Verdict::Yes)?;
        answered(&mut core, ITEM)?;
        let Err(reason) = answered(&mut core, "system-word/system-3") else {
            return Err("a reused word was accepted".into());
        };
        assert_eq!(flags(&core)?, vec![false, true]);
        let data = json!({"session": "system-3", "reason": reason});
        assert_eq!(last(&core)?, (FAILED, Some(data)));
        let open = waiting_from_events(core.events_after(0));
        assert!(open.iter().any(|item| item.id == "system-word/system-3"));
        Ok(())
    }

    #[test]
    fn a_no_on_an_element_records_the_reason_and_changes_nothing() -> R {
        let (_dir, mut core) = element_waits("elementno")?;
        say(&mut core, WordKind::SecurityBan, Verdict::No)?;
        answered(&mut core, ITEM)?;
        assert_eq!(flags(&core)?, vec![true, true]);
        let data = json!({"session": "system-2", "reason": "the owner said no"});
        assert_eq!(last(&core)?, (FAILED, Some(data)));
        Ok(())
    }
}
