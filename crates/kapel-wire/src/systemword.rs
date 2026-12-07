//! A cited owner word must be an owner word record in the journal, used once (R-021, R-088).

use kapel_core::core::{Core, CoreError};
use kapel_env::change::{Actor, Change};
use kapel_env::class::CreateError;
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use kapel_system::archive::ArchiveError;
use kapel_system::change::ChangeError;
use kapel_system::copy::CopyError;
use kapel_system::edit::{Edit, EditError};
use kapel_system::guard::GuardError;
use kapel_system::record::{Author, LifeAuthor, SystemEvent};
use kapel_system::replay::{ReplayError, replay};
use kapel_system::store::{StoreError, SystemStore};
use kapel_system::system::System;
use kapel_word::{OwnerWord, Verdict, WordKind};
use std::fmt::{self, Display as _};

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

impl fmt::Display for CitedWordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BadReference => "the cited owner word is not a reference like J-<number>",
            Self::NoRecord => "the journal has no owner word with the cited number",
            Self::WrongKind => "the cited word is not about security",
            Self::NotYes => "the cited word is not a yes",
            Self::OtherSubject => "the cited word is about another project or system",
            Self::AlreadyUsed => "the cited word is already used",
        })
    }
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
        may_cite(e)
            && e.data
                .as_ref()
                .is_some_and(|data| data["owner_word"].as_str() == Some(reference))
    });
    if used {
        return Err(CitedWordError::AlreadyUsed);
    }
    Ok(())
}

/// The system events that can carry a cited owner word.
fn may_cite(event: &Event) -> bool {
    matches!(
        event.kind.as_str(),
        "system_created" | "system_changed" | "system_copied"
    )
}

/// Why the systems in the journal cannot be trusted.
#[derive(Debug, PartialEq)]
pub enum JournalSystemsError {
    /// The system event with this seq cites an owner word that does not allow it.
    Word {
        seq: u64,
        error: CitedWordError,
    },
    Replay(ReplayError),
}

impl fmt::Display for JournalSystemsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Word { seq, error } => write!(f, "event {seq}: {error}"),
            Self::Replay(error) => error.fmt(f),
        }
    }
}

/// Replays the systems after checking every cited owner word against the events before it and
/// the project of the citing event: systems are Kapel-wide, in one journal (R-021, R-099).
pub fn systems_from_journal(events: &[Recorded]) -> Result<SystemStore, JournalSystemsError> {
    for (index, event) in events.iter().map(Recorded::event).enumerate() {
        if !may_cite(event) {
            continue;
        }
        let Some(data) = &event.data else { continue };
        let Some(cited) = data.get("owner_word") else { continue };
        // A missing system name is left for the replay to refuse.
        let system = data["system"].as_str().unwrap_or_default();
        let checked = cited.as_str().ok_or(CitedWordError::BadReference);
        checked
            .and_then(|reference| check_owner_word(&events[..index], reference, &event.project, system))
            .map_err(|error| JournalSystemsError::Word { seq: event.seq, error })?;
    }
    replay(events.iter().map(Recorded::event)).map_err(JournalSystemsError::Replay)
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
    /// The system events already in the journal cannot be trusted.
    History(JournalSystemsError),
    Create(StoreError),
    Copy(CopyError),
    Change(ChangeError),
    Guard(GuardError),
    Archive(ArchiveError),
    Journal(CoreError),
}

impl fmt::Display for LiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Word(error) => error.fmt(f),
            Self::History(error) => write!(f, "the system history cannot be trusted: {error}"),
            Self::Create(error) => error.fmt(f),
            Self::Copy(CopyError::UnknownSource(name)) => write!(f, "there is no system named {name} to copy"),
            Self::Copy(CopyError::Refused(error)) => error.fmt(f),
            Self::Change(error) => change_words(error, f),
            Self::Guard(error) => guard_words(error, f),
            Self::Archive(error) => archive_words(error, f),
            Self::Journal(error) => error.fmt(f),
        }
    }
}

fn change_words(error: &ChangeError, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match error {
        ChangeError::UnknownName(name) => write!(f, "there is no system named {name}"),
        ChangeError::Archived => f.write_str("the system is archived"),
        ChangeError::BlankWhy => f.write_str("the reason of the change is blank"),
        ChangeError::Edit(EditError::Missing(id)) => write!(f, "there is nothing with the id {id} to remove"),
        ChangeError::Edit(EditError::NoChange) => f.write_str("the edit changes nothing"),
        ChangeError::Edit(EditError::Invalid(error)) => error.fmt(f),
        ChangeError::Hook(breach) => write!(f, "a hook change breaks the class rules: {breach}"),
        ChangeError::VersionOverflow => f.write_str("the system has no next version"),
        ChangeError::Record(why) => write!(f, "the journal record could not be built: {why}"),
    }
}

fn guard_words(error: &GuardError, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match error {
        GuardError::System(error) => change_words(error, f),
        GuardError::UnknownElement(id) => write!(f, "there is no element with the id {id}"),
        GuardError::Refused(error) => error.fmt(f),
        GuardError::NoChange => f.write_str("the element would not change"),
        GuardError::Create(error) => f.write_str(match error {
            CreateError::MissingClass => "the class is missing",
            CreateError::SecurityTopicNotQuality => "a security topic cannot have the quality class",
            CreateError::EmptyId => "the id is empty",
            CreateError::EmptyText => "the text is empty",
        }),
        GuardError::Disabled => f.write_str("a new element must be switched on"),
        GuardError::Invalid(error) => error.fmt(f),
    }
}

fn archive_words(error: &ArchiveError, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match error {
        ArchiveError::UnknownName(name) => write!(f, "there is no system named {name}"),
        ArchiveError::AlreadyArchived(name) => write!(f, "system {name} is already archived"),
        ArchiveError::InUse(projects) => write!(f, "the system builds these projects: {}", projects.join(", ")),
        ArchiveError::UnitsAtWork(units) => write!(f, "units are still at work: {}", units.join(", ")),
    }
}

/// Creates a system and records it (R-012, R-021).
pub fn create_system(core: &mut Core, asked: Asked, system: System) -> Result<(), LiveError> {
    let name = system.name.clone();
    record_checked(core, asked.project, asked.actor, &name, |store| {
        let made = store.create_with(system, asked.actor, asked.author);
        made.map_err(LiveError::Create)
    })
}

/// Copies the source system under the new name and records it; a cited word is about the copy (R-088, R-136).
pub fn copy_system(core: &mut Core, asked: Asked, source: &str, new_name: &str) -> Result<(), LiveError> {
    let author = LifeAuthor::from(asked.author);
    copy_system_by(core, asked.project, asked.actor, &author, source, new_name)
}

/// `copy_system` for an author that may also be the owner (R-136).
pub fn copy_system_by(
    core: &mut Core,
    project: &str,
    actor: &Actor,
    author: &LifeAuthor,
    source: &str,
    new_name: &str,
) -> Result<(), LiveError> {
    record_checked(core, project, actor, new_name, |store| {
        let made = store.copy_system(source, new_name, actor, author);
        made.map_err(LiveError::Copy)
    })
}

/// Applies an edit to the named system and records it.
pub fn change_system(core: &mut Core, asked: Asked, name: &str, edit: &Edit, why: &str) -> Result<(), LiveError> {
    record_checked(core, asked.project, asked.actor, name, |store| {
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
    record_checked(core, asked.project, asked.actor, name, |store| {
        let made = store.change_guard(name, element_id, change, asked.actor, why, asked.author);
        made.map_err(LiveError::Guard)
    })
}

/// Checks a cited owner word, runs the call on the replayed store and appends its event;
/// a refusal records nothing (R-021, R-099).
pub(crate) fn record_checked(
    core: &mut Core,
    project: &str,
    actor: &Actor,
    system: &str,
    call: impl FnOnce(&mut SystemStore) -> Result<SystemEvent, LiveError>,
) -> Result<(), LiveError> {
    if let Actor::OwnerWord(word) = actor {
        let events = core.events_after(0);
        check_owner_word(events, word.reference(), project, system).map_err(LiveError::Word)?;
    }
    let mut store = systems_from_journal(core.events_after(0)).map_err(LiveError::History)?;
    let draft = call(&mut store)?;
    let seq = core.next_seq().map_err(LiveError::Journal)?;
    let event = draft.into_event(seq, project);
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
    use crate::systemlife::archive_system;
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
        for kind in ["system_created", "system_changed", "system_copied"] {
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

    /// Records a switch of the guard as the system store drafts it, without any check of the cited word.
    fn forge(core: &mut Core, change: Change, cited: serde_json::Value) -> Result<u64, Box<dyn std::error::Error>> {
        let mut store = replay(core.events_after(0).iter().map(Recorded::event)).map_err(|e| format!("{e:?}"))?;
        // The store only needs some word to draft a loosening; the cited value is written over it below.
        let word = Actor::owner_word("J-1").filter(|_| !cited.is_null());
        let actor = word.unwrap_or(Actor::Center);
        let author = Author::new(Who {
            role: Role::Center,
            session: Some("s7".into()),
            ..good().who
        });
        let author = author.map_err(|e| format!("{e:?}"))?;
        let draft = store.change_guard("web", "secrets", change, &actor, "why", &author);
        let mut event = draft.map_err(|e| format!("{e:?}"))?.into_event(0, "kapel");
        if let (false, Some(data)) = (cited.is_null(), event.data.as_mut()) {
            data["owner_word"] = cited;
        }
        Ok(core.record(event)?.event().seq)
    }

    /// A journal with "web" created by the center, and that center as an author.
    fn journal(dir: &TestDir) -> Result<(Core, Author), Box<dyn std::error::Error>> {
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = Who {
            session: Some("s7".into()),
            role: Role::Center,
            ..good().who
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        create_system(&mut core, asked, system()).map_err(|e| format!("{e:?}"))?;
        Ok((core, author))
    }

    #[test]
    fn a_forged_history_stops_the_live_path() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemword", "forged-live")?;
        let (mut core, author) = journal(&dir)?;
        let seq = forge(&mut core, Change::SwitchOff, json!("J-999"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        let before = std::fs::read(dir.join("j.jsonl"))?;
        let mut other = system();
        other.name = "cli".into();
        let created = create_system(&mut core, asked, other);
        let edit = Edit::SetLogic("test first".into());
        let changed = change_system(&mut core, asked, "web", &edit, "why");
        let refused = JournalSystemsError::Word {
            seq,
            error: CitedWordError::NoRecord,
        };
        for got in [created, changed] {
            assert!(matches!(&got, Err(LiveError::History(e)) if *e == refused), "{got:?}");
        }
        assert_eq!(std::fs::read(dir.join("j.jsonl"))?, before);
        Ok(())
    }

    #[test]
    fn a_correct_history_replays_from_the_journal() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemword", "history")?;
        let (mut core, author) = journal(&dir)?;
        let proper = core.record(good())?.event().seq;
        forge(&mut core, Change::SwitchOff, json!(format!("J-{proper}")))?;
        forge(&mut core, Change::SwitchOn, json!(null))?;
        let second = core.record(word(WordKind::SecurityBan, Some(Verdict::Yes), "other", "web"))?;
        let second = Actor::owner_word(&format!("J-{}", second.event().seq)).ok_or("no word")?;
        let asked = Asked {
            project: "other",
            actor: &second,
            author: &author,
        };
        let off = change_system_guard(&mut core, asked, "web", "secrets", Change::SwitchOff, "noisy");
        off.map_err(|e| format!("{e:?}"))?;
        let reopened = Core::open(&dir.join("j.jsonl"))?;
        let store = systems_from_journal(reopened.events_after(0)).map_err(|e| format!("{e:?}"))?;
        assert_eq!(store.get("web").ok_or("no system")?.history().len(), 4);
        Ok(())
    }

    #[test]
    fn forged_citations_are_refused_with_the_event_seq() -> Result<(), Box<dyn std::error::Error>> {
        use CitedWordError::{AlreadyUsed, BadReference, NoRecord};
        for (name, expected) in [
            ("none", NoRecord),
            ("later", NoRecord),
            ("reused", AlreadyUsed),
            ("number", BadReference),
        ] {
            let dir = TestDir::new("systemword", name)?;
            let (mut core, _) = journal(&dir)?;
            let proper = core.record(good())?.event().seq;
            let cited = match name {
                "none" => json!("J-999"),
                // The forged event takes the next seq, so the word recorded after it gets the one behind.
                "later" => json!(format!("J-{}", core.next_seq().map_err(|e| format!("{e:?}"))? + 1)),
                "reused" => {
                    forge(&mut core, Change::SwitchOff, json!(format!("J-{proper}")))?;
                    forge(&mut core, Change::SwitchOn, json!(null))?;
                    json!(format!("J-{proper}"))
                }
                _ => json!(7),
            };
            let seq = forge(&mut core, Change::SwitchOff, cited.clone())?;
            let after = core.record(good())?.event().seq;
            if name == "later" {
                assert_eq!(cited, json!(format!("J-{after}")));
            }
            let got = systems_from_journal(core.events_after(0));
            let refused = JournalSystemsError::Word { seq, error: expected };
            assert_eq!(got, Err(refused), "{name}");
        }
        Ok(())
    }

    #[test]
    fn forged_copy_citations_are_refused_with_the_event_seq() -> Result<(), Box<dyn std::error::Error>> {
        use CitedWordError::{AlreadyUsed, NoRecord, OtherSubject};
        for (name, expected) in [
            ("copy-missing", NoRecord),
            ("copy-foreign", OtherSubject),
            ("copy-used", AlreadyUsed),
        ] {
            let dir = TestDir::new("systemword", name)?;
            let (mut core, author) = journal(&dir)?;
            let target = if name == "copy-foreign" { "web" } else { "docs" };
            let yes = Some(Verdict::Yes);
            let said = core.record(word(WordKind::SecurityBan, yes, "kapel", target))?;
            let cited = if name == "copy-missing" {
                "J-999".to_string()
            } else {
                format!("J-{}", said.event().seq)
            };
            let mut store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
            let draft = store.copy_system("web", "docs", &Actor::Center, &author);
            let mut event = draft.map_err(|e| format!("{e:?}"))?.into_event(0, "kapel");
            event.data.as_mut().ok_or("no data")?["owner_word"] = json!(cited);
            event.seq = core.next_seq().map_err(|e| format!("{e:?}"))?;
            let mut seq = core.record(event.clone())?.event().seq;
            if name == "copy-used" {
                systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
                seq = core.record(event)?.event().seq;
            }
            let got = systems_from_journal(core.events_after(0));
            let refused = JournalSystemsError::Word { seq, error: expected };
            assert_eq!(got, Err(refused), "{name}");
        }
        Ok(())
    }

    #[test]
    fn switched_off_security_is_copied_live_only_with_a_word_about_the_copy() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("systemword", "copy-live")?;
        let path = dir.join("j.jsonl");
        let (mut core, author) = journal(&dir)?;
        let center = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        let mut said = |project: &str, target: &str| {
            let yes = word(WordKind::SecurityBan, Some(Verdict::Yes), project, target);
            let seq = core.record(yes)?.event().seq;
            Actor::owner_word(&format!("J-{seq}")).ok_or_else(|| Box::<dyn std::error::Error>::from("no word"))
        };
        let off_word = said("kapel", "web")?;
        let about_source = said("kapel", "web")?;
        let elsewhere = said("other", "docs")?;
        let proper = said("kapel", "docs")?;
        let by = |actor| Asked { actor, ..center };
        let switched = change_system_guard(&mut core, by(&off_word), "web", "secrets", Change::SwitchOff, "noisy");
        switched.map_err(|e| format!("{e:?}"))?;
        let before = std::fs::read(&path)?;
        let got = copy_system(&mut core, center, "web", "docs");
        let required = CopyError::Refused(StoreError::OwnerWordRequired("secrets".into()));
        assert!(matches!(&got, Err(LiveError::Copy(e)) if *e == required), "{got:?}");
        for actor in [&about_source, &elsewhere] {
            let got = copy_system(&mut core, by(actor), "web", "docs");
            let foreign = CitedWordError::OtherSubject;
            assert!(matches!(got, Err(LiveError::Word(e)) if e == foreign), "{got:?}");
        }
        assert_eq!(std::fs::read(&path)?, before);
        copy_system(&mut core, by(&proper), "web", "docs").map_err(|e| format!("{e:?}"))?;
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        assert!(store.get("docs").is_some());
        let on = change_system_guard(&mut core, center, "docs", "secrets", Change::SwitchOn, "back");
        on.map_err(|e| format!("{e:?}"))?;
        let before = std::fs::read(&path)?;
        let again = change_system_guard(&mut core, by(&proper), "docs", "secrets", Change::SwitchOff, "again");
        let used = CitedWordError::AlreadyUsed;
        assert!(matches!(again, Err(LiveError::Word(e)) if e == used), "{again:?}");
        assert_eq!(std::fs::read(&path)?, before);
        Ok(())
    }

    fn owner() -> Result<LifeAuthor, String> {
        let who = Who {
            role: Role::Owner,
            session: None,
            ..good().who
        };
        LifeAuthor::new(who).map_err(|e| format!("{e:?}"))
    }

    #[test]
    fn live_errors_read_as_plain_words() {
        use LiveError as L;
        let word = JournalSystemsError::Word {
            seq: 4,
            error: CitedWordError::NotYes,
        };
        let rows = [
            (
                L::Word(CitedWordError::BadReference),
                "the cited owner word is not a reference like J-<number>",
            ),
            (
                L::Word(CitedWordError::NoRecord),
                "the journal has no owner word with the cited number",
            ),
            (
                L::Word(CitedWordError::WrongKind),
                "the cited word is not about security",
            ),
            (
                L::History(word),
                "the system history cannot be trusted: event 4: the cited word is not a yes",
            ),
            (
                L::Copy(CopyError::UnknownSource("web".into())),
                "there is no system named web to copy",
            ),
            (L::Change(ChangeError::BlankWhy), "the reason of the change is blank"),
            (
                L::Change(ChangeError::Edit(EditError::NoChange)),
                "the edit changes nothing",
            ),
            (
                L::Guard(GuardError::System(ChangeError::Archived)),
                "the system is archived",
            ),
            (L::Guard(GuardError::Create(CreateError::EmptyId)), "the id is empty"),
            (L::Guard(GuardError::Disabled), "a new element must be switched on"),
            (
                L::Archive(ArchiveError::InUse(vec!["a".into(), "b".into()])),
                "the system builds these projects: a, b",
            ),
            (
                L::Journal(CoreError::BatchAborted),
                "an inner batch failed; the whole batch is rolled back",
            ),
        ];
        for (error, words) in rows {
            assert_eq!(error.to_string(), words);
        }
    }

    #[test]
    fn the_owner_copies_a_system_and_archives_the_copy() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemword", "owner-life")?;
        let (mut core, _) = journal(&dir)?;
        let owner = owner()?;
        let copied = copy_system_by(&mut core, "kapel", &Actor::Center, &owner, "web", "docs");
        copied.map_err(|e| format!("{e:?}"))?;
        archive_system(&mut core, "kapel", "docs", &owner).map_err(|e| format!("{e:?}"))?;
        let reopened = Core::open(&dir.join("j.jsonl"))?;
        let events = reopened.events_after(0);
        let written: Vec<_> = events
            .iter()
            .map(Recorded::event)
            .filter(|e| e.kind.starts_with("system_"))
            .skip(1)
            .collect();
        let kinds: Vec<_> = written.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["system_copied", "system_archived"]);
        assert!(written.iter().all(|e| e.who.role == Role::Owner));
        let store = systems_from_journal(events).map_err(|e| format!("{e:?}"))?;
        assert!(store.get("docs").ok_or("no copy")?.is_archived());
        Ok(())
    }

    #[test]
    fn an_owner_copy_of_switched_off_security_needs_a_real_word() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemword", "owner-guard")?;
        let path = dir.join("j.jsonl");
        let (mut core, _) = journal(&dir)?;
        let off_word = core.record(good())?.event().seq;
        forge(&mut core, Change::SwitchOff, json!(format!("J-{off_word}")))?;
        let owner = owner()?;
        let copy = |core: &mut Core, actor: &Actor| copy_system_by(core, "kapel", actor, &owner, "web", "docs");
        let before = std::fs::read(&path)?;
        let got = copy(&mut core, &Actor::Center);
        let required = CopyError::Refused(StoreError::OwnerWordRequired("secrets".into()));
        assert!(matches!(&got, Err(LiveError::Copy(e)) if *e == required), "{got:?}");
        let missing = Actor::owner_word("J-999").ok_or("no word")?;
        let got = copy(&mut core, &missing);
        let no_record = CitedWordError::NoRecord;
        assert!(matches!(got, Err(LiveError::Word(e)) if e == no_record), "{got:?}");
        assert_eq!(std::fs::read(&path)?, before);
        let said = word(WordKind::SecurityBan, Some(Verdict::Yes), "kapel", "docs");
        let said = format!("J-{}", core.record(said)?.event().seq);
        let proper = Actor::owner_word(&said).ok_or("no word")?;
        copy(&mut core, &proper).map_err(|e| format!("{e:?}"))?;
        let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
        assert!(store.get("docs").is_some());
        Ok(())
    }
}
