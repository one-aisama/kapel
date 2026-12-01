//! A cited owner word must be an owner word record in the journal, used once (R-021, R-088).

use kapel_core::core::{Core, CoreError};
use kapel_env::change::{Actor, Change};
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use kapel_system::change::ChangeError;
use kapel_system::edit::Edit;
use kapel_system::guard::GuardError;
use kapel_system::record::{Author, SystemEvent};
use kapel_system::replay::{ReplayError, replay};
use kapel_system::store::{StoreError, SystemStore};
use kapel_system::system::System;
use kapel_word::{OwnerWord, Verdict, WordKind};

/// Why a cited owner word does not allow a change of a system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CitedWordError {
    /// The reference is not `J-<seq>`.
    BadReference,
    /// No owner word record, written by the owner, has this seq.
    NoRecord,
    /// The word is not about a security ban or a security class change.
    WrongKind,
    NotYes,
    /// The word is about another project or another system.
    OtherSubject,
    /// An earlier system change already cites this word.
    AlreadyUsed,
}

/// Accepts the reference only for an unused yes of the owner about this system of this project.
pub fn check_owner_word(
    events: &[Recorded],
    reference: &str,
    project: &str,
    system: &str,
) -> Result<(), CitedWordError> {
    let seq = reference
        .strip_prefix("J-")
        .and_then(|digits| digits.parse::<u64>().ok())
        // One spelling per record, so that the comparison of citations cannot be bypassed.
        .filter(|seq| format!("J-{seq}") == reference)
        .ok_or(CitedWordError::BadReference)?;
    let word = events
        .iter()
        .map(Recorded::event)
        .find(|e| e.seq == seq)
        .and_then(owner_record)
        .ok_or(CitedWordError::NoRecord)?;
    if !matches!(word.kind, WordKind::SecurityBan | WordKind::SecurityClassChange) {
        return Err(CitedWordError::WrongKind);
    }
    if word.verdict != Some(Verdict::Yes) {
        return Err(CitedWordError::NotYes);
    }
    if word.subject.project != project || word.subject.target != system {
        return Err(CitedWordError::OtherSubject);
    }
    let used = events.iter().map(Recorded::event).any(|e| {
        matches!(e.kind.as_str(), "system_created" | "system_changed")
            && e.data
                .as_ref()
                .is_some_and(|data| data["owner_word"].as_str() == Some(reference))
    });
    if used {
        return Err(CitedWordError::AlreadyUsed);
    }
    Ok(())
}

/// Who asks for a change of a system, and in which project.
#[derive(Debug, Clone, Copy)]
pub struct Asked<'a> {
    pub project: &'a str,
    pub actor: &'a Actor,
    pub author: &'a Author,
}

/// Why a system was not created or changed.
#[derive(Debug)]
pub enum LiveError {
    Word(CitedWordError),
    /// The system events already in the journal do not replay.
    Replay(ReplayError),
    Create(StoreError),
    Change(ChangeError),
    Guard(GuardError),
    Journal(CoreError),
}

/// Creates a system and records it (R-012, R-021).
pub fn create_system(core: &mut Core, asked: Asked, system: System) -> Result<(), LiveError> {
    let name = system.name.clone();
    record_checked(core, asked, &name, |store| {
        let made = store.create_with(system, asked.actor, asked.author);
        made.map_err(LiveError::Create)
    })
}

/// Applies an edit to the named system and records it.
pub fn change_system(core: &mut Core, asked: Asked, name: &str, edit: &Edit, why: &str) -> Result<(), LiveError> {
    record_checked(core, asked, name, |store| {
        let made = store.change(name, edit, asked.actor, why, asked.author);
        made.map_err(LiveError::Change)
    })
}

/// Changes one guard or check of the named system and records it.
pub fn change_system_guard(
    core: &mut Core,
    asked: Asked,
    name: &str,
    element_id: &str,
    change: Change,
    why: &str,
) -> Result<(), LiveError> {
    record_checked(core, asked, name, |store| {
        let made = store.change_guard(name, element_id, change, asked.actor, why, asked.author);
        made.map_err(LiveError::Guard)
    })
}

/// Checks a cited owner word, runs the call on the replayed store and appends its event;
/// a refusal records nothing (R-021, R-099).
fn record_checked(
    core: &mut Core,
    asked: Asked,
    system: &str,
    call: impl FnOnce(&mut SystemStore) -> Result<SystemEvent, LiveError>,
) -> Result<(), LiveError> {
    if let Actor::OwnerWord(word) = asked.actor {
        let events = core.events_after(0);
        check_owner_word(events, word.reference(), asked.project, system).map_err(LiveError::Word)?;
    }
    let events = core.events_after(0).iter().map(Recorded::event);
    let mut store = replay(events).map_err(LiveError::Replay)?;
    let draft = call(&mut store)?;
    let seq = core.next_seq().map_err(LiveError::Journal)?;
    let event = draft.into_event(seq, asked.project);
    core.append(event).map(drop).map_err(LiveError::Journal)
}

/// The word of an `owner_word` event made in the role of the owner.
fn owner_record(event: &Event) -> Option<OwnerWord> {
    if event.kind != "owner_word" || event.who.role != Role::Owner {
        return None;
    }
    serde_json::from_value(event.data.clone()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::word::word_event;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_word::Subject;
    use serde_json::json;

    fn word(kind: WordKind, verdict: Option<Verdict>, project: &str, target: &str) -> Event {
        word_event(&OwnerWord {
            kind,
            text: "yes".into(),
            subject: Subject {
                project: project.into(),
                target: target.into(),
            },
            at_ms: 7,
            verdict,
            reason: None,
            plan_change: None,
        })
    }

    fn good() -> Event {
        word(WordKind::SecurityBan, Some(Verdict::Yes), "kapel", "web")
    }

    fn citation(kind: &str, reference: &str) -> Event {
        let event = SystemEvent {
            kind: kind.into(),
            who: good().who,
            package_version: "2".into(),
            data: json!({"system": "web", "owner_word": reference}),
        };
        event.into_event(0, "kapel")
    }

    fn system() -> System {
        System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: vec![Element {
                    id: "secrets".into(),
                    kind: ElementKind::Guard,
                    class: Class::Security,
                    topic: Topic::Secrets,
                    enabled: true,
                    text: "no secrets".into(),
                }],
                docs: vec![],
            },
        }
    }

    #[test]
    fn loosening_is_recorded_only_with_a_real_unused_word() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemword", "live")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let center = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, center, system()).map_err(|e| format!("{e:?}"))?;
        let unrelated = core.record(word(WordKind::Stack, Some(Verdict::Yes), "kapel", "web"))?;
        let unrelated = format!("J-{}", unrelated.event().seq);
        let proper = format!("J-{}", core.record(good())?.event().seq);
        let off = |core: &mut Core, reference: &str| {
            let actor = Actor::owner_word(reference).unwrap_or(Actor::Center);
            let asked = Asked {
                actor: &actor,
                ..center
            };
            change_system_guard(core, asked, "web", "secrets", Change::SwitchOff, "noisy")
        };
        let refused = |core: &mut Core, reference: &str, expected| {
            let before = std::fs::read(&path)?;
            let got = off(core, reference);
            assert!(matches!(got, Err(LiveError::Word(e)) if e == expected), "{got:?}");
            assert_eq!(std::fs::read(&path)?, before);
            Ok::<_, std::io::Error>(())
        };
        refused(&mut core, "J-999", CitedWordError::NoRecord)?;
        refused(&mut core, &unrelated, CitedWordError::WrongKind)?;
        off(&mut core, &proper).map_err(|e| format!("{e:?}"))?;
        let on = change_system_guard(&mut core, center, "web", "secrets", Change::SwitchOn, "back");
        on.map_err(|e| format!("{e:?}"))?;
        refused(&mut core, &proper, CitedWordError::AlreadyUsed)?;
        let edit = Edit::SetLogic("test first".into());
        change_system(&mut core, center, "web", &edit, "why").map_err(|e| format!("{e:?}"))?;
        let reopened = Core::open(&path)?;
        let events = reopened.events_after(0).iter().map(Recorded::event);
        let store = replay(events).map_err(|e| format!("{e:?}"))?;
        let entry = store.get("web").ok_or("no system")?;
        assert_eq!(entry.system().logic, "test first");
        assert_eq!(entry.history().len(), 4);
        assert!(!entry.history()[1].system.package.elements[0].enabled);
        Ok(())
    }

    #[test]
    fn only_an_unused_yes_of_the_owner_about_this_system_is_accepted() -> Result<(), Box<dyn std::error::Error>> {
        use CitedWordError::{AlreadyUsed, BadReference, NoRecord, NotYes, OtherSubject, WrongKind};
        let dir = TestDir::new("systemword", "rows")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut record = |event| core.record(event).map(|recorded| format!("J-{}", recorded.event().seq));
        let yes = Some(Verdict::Yes);
        let ban = WordKind::SecurityBan;
        let (mut by_center, mut note, mut broken) = (good(), good(), good());
        by_center.who.role = Role::Center;
        note.kind = "note".into();
        broken.data = Some(json!({"kind": "security_ban"}));
        let mut rows = vec![
            (record(good())?, Ok(())),
            (
                record(word(WordKind::SecurityClassChange, yes, "kapel", "web"))?,
                Ok(()),
            ),
            (record(by_center)?, Err(NoRecord)),
            (record(note)?, Err(NoRecord)),
            (record(broken)?, Err(NoRecord)),
            ("J-999".to_string(), Err(NoRecord)),
            (record(word(WordKind::Stack, yes, "kapel", "web"))?, Err(WrongKind)),
            (record(word(ban, Some(Verdict::No), "kapel", "web"))?, Err(NotYes)),
            (record(word(ban, None, "kapel", "web"))?, Err(NotYes)),
            (record(word(ban, yes, "other", "web"))?, Err(OtherSubject)),
            (record(word(ban, yes, "kapel", "cli"))?, Err(OtherSubject)),
        ];
        for kind in ["system_created", "system_changed"] {
            let used = record(good())?;
            record(citation(kind, &used))?;
            rows.push((used, Err(AlreadyUsed)));
        }
        for bad in ["", "J-", "7", "j-2", "J-02", "J-+2", " J-2", "J-2 ", "J-x"] {
            rows.push((bad.to_string(), Err(BadReference)));
        }
        for (reference, expected) in rows {
            let got = check_owner_word(core.events_after(0), &reference, "kapel", "web");
            assert_eq!(got, expected, "{reference:?}");
        }
        Ok(())
    }
}
