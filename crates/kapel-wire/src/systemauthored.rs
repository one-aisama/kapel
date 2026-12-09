//! A system file written by a session is applied to the journal with that session as author (R-011, R-136).

use kapel_core::core::{Core, CoreError};
use kapel_env::change::{self, Actor};
use kapel_env::class::Element;
use kapel_env::package::PackageError;
use kapel_journal::{Event, KAPEL_WIDE, Recorded, Who};
use kapel_model::Role;
use kapel_system::authored::{Step, steps};
use kapel_system::change::ChangeError;
use kapel_system::edit::Edit;
use kapel_system::guard::GuardError;
use kapel_system::record::Author;
use kapel_system::replayguard::{Breach, Rule};
use kapel_system::system::System;
use serde::Deserialize;
use serde_json::json;
use std::fmt;

use crate::base::draft_in;
use crate::systemword::{
    Asked, LiveError, change_system, change_system_guard, create_system, record_checked, systems_from_journal,
};

const REQUESTED: &str = "system_session_requested";
/// The project of the owner's words about systems.
const WORD_PROJECT: &str = "kapel";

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

/// Why a written system was not applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotApplied {
    pub reason: String,
    /// A rewrite step is refused only for lack of the owner's word (R-088).
    pub needs_word: bool,
}

impl fmt::Display for NotApplied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for NotApplied {}

impl From<String> for NotApplied {
    fn from(reason: String) -> Self {
        Self {
            reason,
            needs_word: false,
        }
    }
}

impl From<CoreError> for NotApplied {
    fn from(error: CoreError) -> Self {
        error.to_string().into()
    }
}

impl From<LiveError> for NotApplied {
    fn from(error: LiveError) -> Self {
        error.to_string().into()
    }
}

/// Creates the written system, or rewrites the stored system `name` into it; a refusal records nothing.
/// Returns the name of the system.
pub fn apply_authored(core: &mut Core, number: &str, name: Option<&str>, text: &str) -> Result<String, NotApplied> {
    apply(core, number, name, text, None, None)
}

/// `apply_authored` where a step that needs the owner's word cites the word of this journal reference;
/// one word covers one step (R-021, R-088).
pub fn apply_by_word(core: &mut Core, number: &str, name: &str, text: &str, word: &str) -> Result<String, NotApplied> {
    apply(core, number, Some(name), text, Some(word), None)
}

/// `apply_by_word` limited to the steps of the rewrite that touch the element `element_id`; the word covers them.
/// A rewrite with no step left for the element changes nothing and is Ok (already applied).
pub fn apply_element_by_word(
    core: &mut Core,
    number: &str,
    name: &str,
    text: &str,
    element_id: &str,
    word: &str,
) -> Result<String, NotApplied> {
    apply(core, number, Some(name), text, Some(word), Some(element_id))
}

fn touches(step: &Step, id: &str) -> bool {
    match step {
        Step::Guard { id: of, .. } => of == id,
        Step::AddGuard(element) => element.id == id,
        Step::Edit(Edit::PutHook(hook)) => hook.part.id == id,
        Step::Edit(Edit::RemoveHook { id: of }) => of == id,
        Step::Edit(_) => false,
    }
}

fn apply(
    core: &mut Core,
    number: &str,
    name: Option<&str>,
    text: &str,
    word: Option<&str>,
    only: Option<&str>,
) -> Result<String, NotApplied> {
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
        create_system(core, asked, written)?;
        return Ok(made);
    };
    let store = systems_from_journal(core.events_after(0)).map_err(|e| e.to_string())?;
    let stored = store.get(name).ok_or_else(|| format!("there is no system {name}"))?;
    let mut steps = steps(stored.system(), &written).map_err(|e| e.to_string())?;
    if let Some(id) = only {
        steps.retain(|step| touches(step, id));
        if steps.is_empty() {
            return Ok(name.to_string());
        }
    }
    if steps.is_empty() {
        return Err(format!("nothing changed in system {name}").into());
    }
    let why = format!("rewritten by session {number}");
    core.batch(|core| {
        for step in &steps {
            let Err(error) = take(core, asked, name, step, &why) else {
                continue;
            };
            let Some(reason) = word_needed(step, &error) else {
                return Err(NotApplied::from(error));
            };
            let Some(actor) = word.and_then(Actor::owner_word) else {
                return Err(NotApplied {
                    reason,
                    needs_word: true,
                });
            };
            let by_word = Asked {
                project: WORD_PROJECT,
                actor: &actor,
                author: &author,
            };
            take(core, by_word, name, step, &why)?;
        }
        Ok(())
    })?;
    Ok(name.to_string())
}

/// Applies one step of a rewrite to the named system and records it.
pub(crate) fn take(core: &mut Core, asked: Asked, name: &str, step: &Step, why: &str) -> Result<(), LiveError> {
    match step {
        Step::Edit(edit) => change_system(core, asked, name, edit, why),
        Step::Guard { id, change } => change_system_guard(core, asked, name, id, change.clone(), why),
        Step::AddGuard(element) => add_system_guard(core, asked, name, element.clone(), why),
    }
}

/// What to tell when the step is refused only for lack of the owner's word.
pub(crate) fn word_needed(step: &Step, error: &LiveError) -> Option<String> {
    let what = match (step, error) {
        (Step::Guard { id, change }, LiveError::Guard(GuardError::Refused(change::ChangeError::OwnerWordRequired))) => {
            format!("the change {change:?} of element {id}")
        }
        (Step::Edit(edit), LiveError::Change(ChangeError::Hook(Breach { element, rule })))
            if *rule == Rule::Refused(change::ChangeError::OwnerWordRequired) =>
        {
            format!("the change {edit:?} of hook {element}")
        }
        _ => return None,
    };
    Some(format!("{what} needs the owner's word"))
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
    use crate::word::word_event;
    use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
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
        assert!(refused.is_err_and(|e| e.needs_word));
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
        assert!(same.is_err_and(|e| e.reason.contains("nothing changed")));
        assert_eq!(core.events_after(0), before);
        Ok(())
    }

    #[test]
    fn a_security_element_is_switched_off_only_by_one_unused_word_about_its_system() -> R {
        let dir = TestDir::new("systemauthored", "word")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        apply_authored(&mut core, "system-1", None, &file("web").to_string())?;
        let mut off = file("web");
        off["package"]["elements"][0]["enabled"] = json!(false);
        let off = off.to_string();
        let before = core.events_after(0).to_vec();
        let refused = apply_authored(&mut core, "system-2", Some("web"), &off).err();
        let refused = refused.ok_or("applied without a word")?;
        assert!(refused.needs_word);
        assert_eq!(
            refused.reason,
            "the change SwitchOff of element secrets needs the owner's word"
        );
        assert_eq!(core.events_after(0), before);
        let mut said = |target: &str| -> Result<String, CoreError> {
            let word = OwnerWord {
                kind: WordKind::SecurityBan,
                text: "yes".into(),
                subject: Subject {
                    project: "kapel".into(),
                    target: target.into(),
                },
                at_ms: 7,
                verdict: Some(Verdict::Yes),
                reason: None,
                plan_change: None,
            };
            Ok(format!("J-{}", core.record(word_event(&word))?.event().seq))
        };
        let (other, word) = (said("cli")?, said("web")?);
        let before = core.events_after(0).to_vec();
        let refused = apply_by_word(&mut core, "system-2", "web", &off, &other);
        assert!(refused.is_err_and(|e| e.reason.contains("about another project or system")));
        assert_eq!(core.events_after(0), before);
        apply_by_word(&mut core, "system-2", "web", &off, &word)?;
        let cited = core.events_after(0).last().ok_or("no event")?.event();
        let data = cited.data.as_ref().ok_or("no data")?;
        assert_eq!(
            (cited.project.as_str(), data["owner_word"].as_str()),
            ("kapel", Some(word.as_str()))
        );
        apply_authored(&mut core, "system-3", Some("web"), &file("web").to_string())?;
        let before = core.events_after(0).to_vec();
        let again = apply_by_word(&mut core, "system-4", "web", &off, &word);
        assert!(again.is_err_and(|e| e.reason.contains("the cited word is already used")));
        assert_eq!(core.events_after(0), before);
        Ok(())
    }

    #[test]
    fn two_security_elements_are_switched_off_each_by_its_own_word() -> R {
        let dir = TestDir::new("systemauthored", "twochanges")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut both = file("web");
        let mut second = both["package"]["elements"][0].clone();
        second["id"] = json!("more");
        both["package"]["elements"] = json!([both["package"]["elements"][0], second]);
        apply_authored(&mut core, "system-1", None, &both.to_string())?;
        let mut off = both.clone();
        off["package"]["elements"][0]["enabled"] = json!(false);
        off["package"]["elements"][1]["enabled"] = json!(false);
        let off = off.to_string();
        let mut said = |at_ms: u64| -> Result<String, CoreError> {
            let word = OwnerWord {
                kind: WordKind::SecurityBan,
                text: "yes".into(),
                subject: Subject {
                    project: "kapel".into(),
                    target: "web".into(),
                },
                at_ms,
                verdict: Some(Verdict::Yes),
                reason: None,
                plan_change: None,
            };
            Ok(format!("J-{}", core.record(word_event(&word))?.event().seq))
        };
        let (first, other) = (said(7)?, said(8)?);
        apply_element_by_word(&mut core, "system-2", "web", &off, "secrets", &first)?;
        let before = core.events_after(0).to_vec();
        let again = apply_element_by_word(&mut core, "system-3", "web", &off, "more", &first);
        assert!(again.is_err_and(|e| e.reason.contains("the cited word is already used")));
        assert_eq!(core.events_after(0), before);
        apply_element_by_word(&mut core, "system-3", "web", &off, "more", &other)?;
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        let web = store.get("web").ok_or("no web")?.system();
        assert_eq!(
            serde_json::to_value(web)?["package"]["elements"],
            serde_json::from_str::<Value>(&off)?["package"]["elements"]
        );
        let before = core.events_after(0).to_vec();
        apply_element_by_word(&mut core, "system-4", "web", &off, "more", &other)?;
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
            assert!(refused.is_err_and(|e| e.reason.contains("a system needs at least one package element")));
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
        assert!(refused.is_err_and(|e| e.reason.contains("line 1 column")));
        assert_eq!(core.events_after(0), before);
        Ok(())
    }
}
