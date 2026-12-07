//! The store rebuilt from its journal events, refusing any broken one (R-012, R-099, R-136).

use std::fmt;

use kapel_env::change::Actor;
use kapel_journal::Who;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::archive::ArchiveError;
use crate::copy::CopyError;
use crate::hookrules::check_hooks;
use crate::record::{Author, AuthorError, LifeAuthor};
use crate::replayguard::{Breach, recheck};
use crate::shipped::is_shipped;
use crate::store::{Revision, StoreError, SystemStore};
use crate::system::{System, SystemError};

/// The broken event that stopped the replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayError {
    pub seq: u64,
    pub fault: Fault,
}

/// What is wrong with the event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// This field of the data is missing or unreadable.
    Data(&'static str),
    Author(AuthorError),
    Create(StoreError),
    UnknownName(String),
    /// `was` differs from the stored content.
    WasMismatch,
    Invalid(SystemError),
    /// The new content has another name.
    Renamed,
    /// The new version is not the stored one plus one.
    Version,
    /// A guard or check changed against the class rules.
    Guard(Breach),
    /// A hook changed against the class rules.
    Hook(Breach),
    /// The origin version is not the one the origin system has at this point.
    OriginVersion,
    /// The content differs from what copying the origin under this name gives.
    CopyContent,
    Copy(CopyError),
    Archive(ArchiveError),
    /// A change of a system after its archive (R-136).
    Archived,
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "event {}: {}", self.seq, self.fault)
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Data(field) => write!(f, "the field {field} is missing or unreadable"),
            Self::Author(error) => error.fmt(f),
            Self::Create(error) => error.fmt(f),
            Self::UnknownName(name) => write!(f, "there is no system named {name}"),
            Self::WasMismatch => f.write_str("the old content differs from the stored one"),
            Self::Invalid(error) => error.fmt(f),
            Self::Renamed => f.write_str("the new content has another name"),
            Self::Version => f.write_str("the new version is not the next one"),
            Self::Guard(breach) => write!(f, "a guard change breaks the class rules: {breach}"),
            Self::Hook(breach) => write!(f, "a hook change breaks the class rules: {breach}"),
            Self::OriginVersion => f.write_str("the origin system is not at the named version"),
            Self::CopyContent => f.write_str("the content differs from a copy of the origin"),
            Self::Copy(CopyError::UnknownSource(name)) => write!(f, "there is no source system named {name}"),
            Self::Copy(CopyError::Refused(error)) => write!(f, "the copy is refused: {error}"),
            Self::Archive(ArchiveError::UnknownName(name)) => write!(f, "there is no system named {name} to archive"),
            Self::Archive(ArchiveError::AlreadyArchived(name)) => write!(f, "the system {name} is archived already"),
            Self::Archive(ArchiveError::InUse(all)) => write!(f, "the system is used by: {}", all.join(", ")),
            Self::Archive(ArchiveError::UnitsAtWork(all)) => write!(f, "units are still at work: {}", all.join(", ")),
            Self::Archived => f.write_str("the system is already archived and cannot change"),
        }
    }
}

/// Builds the store from the system events, in the given order; other kinds are skipped.
pub fn replay<'a>(events: impl IntoIterator<Item = &'a kapel_journal::Event>) -> Result<SystemStore, ReplayError> {
    let mut store = SystemStore::default();
    for event in events {
        let apply = match event.kind.as_str() {
            "system_created" => created,
            "system_changed" => changed,
            "system_copied" => copied,
            "system_archived" => archived,
            _ => continue,
        };
        let broken = |fault| ReplayError { seq: event.seq, fault };
        let data = event.data.as_ref().unwrap_or(&Value::Null);
        apply(&mut store, data, &event.who).map_err(broken)?;
    }
    Ok(store)
}

fn field<T: DeserializeOwned>(data: &Value, name: &'static str) -> Result<T, Fault> {
    let value = data.get(name).ok_or(Fault::Data(name))?;
    T::deserialize(value).map_err(|_| Fault::Data(name))
}

/// Without an "owner_word" key the center made the change.
fn actor(data: &Value) -> Result<Actor, Fault> {
    let Some(word) = data.get("owner_word") else {
        return Ok(Actor::Center);
    };
    let actor = word.as_str().and_then(Actor::owner_word);
    actor.ok_or(Fault::Data("owner_word"))
}

fn created(store: &mut SystemStore, data: &Value, who: &Who) -> Result<(), Fault> {
    // The program writes only the shipped system, and never with the owner's word.
    let name = data.get("system").and_then(Value::as_str);
    let shipped = name.is_some_and(|name| is_shipped(name, data, who));
    if !shipped {
        Author::new(who.clone()).map_err(Fault::Author)?;
    }
    let content: System = field(data, "content")?;
    if field::<String>(data, "system")? != content.name {
        return Err(Fault::Data("system"));
    }
    let actor = if shipped { Actor::Center } else { actor(data)? };
    store.save_new(content, &actor, who).map_err(Fault::Create)?;
    Ok(())
}

/// The "origin" of a copy event.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CopiedFrom {
    system: String,
    version: u32,
}

fn copied(store: &mut SystemStore, data: &Value, who: &Who) -> Result<(), Fault> {
    let author = LifeAuthor::new(who.clone()).map_err(Fault::Author)?;
    let name: String = field(data, "system")?;
    let origin: CopiedFrom = field(data, "origin")?;
    let content: System = field(data, "content")?;
    let actor = actor(data)?;
    let source = store.get(&origin.system);
    let source = source.ok_or_else(|| Fault::UnknownName(origin.system.clone()))?;
    if source.system().version().0 != origin.version {
        return Err(Fault::OriginVersion);
    }
    let copy = store.copy_stored(&origin.system, &name, &actor, &author);
    copy.map_err(Fault::Copy)?;
    // A refused replay drops the whole store, so the saved copy may be compared afterwards.
    if store.get(&name).map(|saved| saved.system()) != Some(&content) {
        return Err(Fault::CopyContent);
    }
    Ok(())
}

/// The store archives with no users: whether a project used the system is checked live,
/// not on replay.
fn archived(store: &mut SystemStore, data: &Value, who: &Who) -> Result<(), Fault> {
    let author = LifeAuthor::new(who.clone()).map_err(Fault::Author)?;
    let name: String = field(data, "system")?;
    store.archive(&name, &[], &author).map_err(Fault::Archive)?;
    Ok(())
}

fn changed(store: &mut SystemStore, data: &Value, who: &Who) -> Result<(), Fault> {
    let author = Author::new(who.clone()).map_err(Fault::Author)?;
    let name: String = field(data, "system")?;
    let (was, became): (System, System) = (field(data, "was")?, field(data, "became")?);
    let entry = store.entries.get_mut(&name);
    let entry = entry.ok_or_else(|| Fault::UnknownName(name.clone()))?;
    if entry.archived {
        return Err(Fault::Archived);
    }
    if was != entry.system {
        return Err(Fault::WasMismatch);
    }
    became.validate().map_err(Fault::Invalid)?;
    if became.name != name {
        return Err(Fault::Renamed);
    }
    if entry.system.version().0.checked_add(1) != Some(became.version().0) {
        return Err(Fault::Version);
    }
    let actor = actor(data)?;
    recheck(&entry.system.package, &became.package, &actor).map_err(Fault::Guard)?;
    check_hooks(&entry.system.hooks, &became.hooks, &actor).map_err(Fault::Hook)?;
    entry.history.push(Revision {
        system: became.clone(),
        // `Author::new` guarantees a session.
        session: author.who().session.clone().unwrap_or_default(),
        restored: data.get("restored") == Some(&Value::Bool(true)),
    });
    entry.system = became;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{ActionKind, Hook, Moment, Part};
    use crate::edit::Edit;
    use crate::replayguard::Rule;
    use crate::store::tests::{author, system};
    use kapel_env::change::{Change, ChangeError};
    use kapel_env::class::{Class, CreateError, Topic};
    use kapel_journal::Event;
    use kapel_model::Role;
    use serde_json::json;

    fn built() -> (SystemStore, Vec<Event>) {
        let mut store = SystemStore::default();
        let create = store.create(system("web"), &author("s7")).unwrap();
        let edit = Edit::SetLogic("test first".into());
        let change = store
            .change("web", &edit, &Actor::Center, "why", &author("s8"))
            .unwrap();
        let owner = Actor::owner_word("J-7").unwrap();
        let guard = store.change_guard("web", "secrets", Change::SwitchOff, &owner, "why", &author("s9"));
        let drafts = [create, change, guard.unwrap()];
        let events = (1..).zip(drafts).map(|(seq, draft)| draft.into_event(seq, "demo"));
        (store, events.collect())
    }

    #[test]
    fn a_stored_system_with_an_old_counter_body_still_replays() {
        let mut old = system("web");
        let mut counter = old.rules[0].clone();
        counter.id = "fails".into();
        old.counters = vec![counter];
        let mut store = SystemStore::default();
        let refused = store.create(old.clone(), &author("s7"));
        assert!(matches!(refused, Err(StoreError::Invalid(SystemError::Counter { .. }))));
        let create = store.save_new(old, &Actor::Center, author("s7").who()).unwrap();
        let refused = store.copy_system("web", "docs", &Actor::Center, &author("s8"));
        assert!(matches!(refused, Err(CopyError::Refused(StoreError::Invalid(_)))));
        let copy = store.copy_stored("web", "docs", &Actor::Center, &author("s8"));
        let drafts = [create, copy.unwrap()];
        let events = (1..).zip(drafts).map(|(seq, draft)| draft.into_event(seq, "demo"));
        let events: Vec<Event> = events.collect();
        assert_eq!(replay(&events), Ok(store));
    }

    #[test]
    fn replay_errors_read_as_plain_words() {
        let breach = || Breach {
            element: "x".into(),
            rule: Rule::Reshaped,
        };
        let taken = || StoreError::Duplicate("web".into());
        let rows = [
            (Fault::Data("was"), "the field was is missing or unreadable"),
            (
                Fault::Author(AuthorError::NoSession),
                "the author has no session number",
            ),
            (Fault::Create(taken()), "a system named web already exists"),
            (Fault::UnknownName("web".into()), "there is no system named web"),
            (Fault::WasMismatch, "the old content differs from the stored one"),
            (Fault::Invalid(SystemError::BlankName), "the name of a system is blank"),
            (Fault::Renamed, "the new content has another name"),
            (Fault::Version, "the new version is not the next one"),
            (
                Fault::Guard(breach()),
                "a guard change breaks the class rules: x: the kind or topic differs",
            ),
            (
                Fault::Hook(breach()),
                "a hook change breaks the class rules: x: the kind or topic differs",
            ),
            (Fault::OriginVersion, "the origin system is not at the named version"),
            (Fault::CopyContent, "the content differs from a copy of the origin"),
            (
                Fault::Copy(CopyError::UnknownSource("web".into())),
                "there is no source system named web",
            ),
            (
                Fault::Copy(CopyError::Refused(taken())),
                "the copy is refused: a system named web already exists",
            ),
            (
                Fault::Archive(ArchiveError::UnknownName("web".into())),
                "there is no system named web to archive",
            ),
            (
                Fault::Archive(ArchiveError::AlreadyArchived("web".into())),
                "the system web is archived already",
            ),
            (
                Fault::Archive(ArchiveError::InUse(vec!["a".into(), "b".into()])),
                "the system is used by: a, b",
            ),
            (
                Fault::Archive(ArchiveError::UnitsAtWork(vec!["p/U-1".into()])),
                "units are still at work: p/U-1",
            ),
            (Fault::Archived, "the system is already archived and cannot change"),
        ];
        for (fault, text) in rows {
            assert_eq!(ReplayError { seq: 4, fault }.to_string(), format!("event 4: {text}"));
        }
    }

    #[test]
    fn replay_gives_an_equal_store_and_skips_other_kinds() {
        let (store, mut events) = built();
        let mut other = events[0].clone();
        other.kind = "unit_started".into();
        events.push(other);
        assert_eq!(replay(&events), Ok(store));
    }

    #[test]
    fn broken_events_are_refused_with_their_seq() {
        let events = built().1;
        let refused = |events: &[Event], seq, fault| {
            assert_eq!(replay(events), Err(ReplayError { seq, fault }));
        };
        let mut mismatch = events.clone();
        mismatch[1].data.as_mut().unwrap()["was"]["logic"] = json!("other");
        refused(&mismatch, 2, Fault::WasMismatch);
        let duplicate = [events[0].clone(), events[0].clone()];
        refused(&duplicate, 1, Fault::Create(StoreError::Duplicate("web".into())));
        let mut gap = events.clone();
        gap[1].data.as_mut().unwrap()["became"]["package"]["version"] = json!(3);
        refused(&gap, 2, Fault::Version);
        let mut anonymous = events;
        anonymous[2].who.session = None;
        refused(&anonymous, 3, Fault::Author(AuthorError::NoSession));
    }

    fn hook(id: &str, class: Class) -> Hook {
        Hook {
            part: Part {
                id: id.into(),
                description: "d".into(),
                location: "l".into(),
                body: "b".into(),
                roles: Vec::new(),
            },
            moment: Moment::AfterAction,
            action: ActionKind::ChangeFile,
            enabled: true,
            class,
            topic: Topic::Other,
        }
    }

    /// The owner switches off the security hook, then the center rewrites the quality one.
    fn hooked() -> (SystemStore, Vec<Event>) {
        let mut web = system("web");
        web.hooks = vec![hook("scan", Class::Security), hook("style", Class::Quality)];
        let mut store = SystemStore::default();
        let create = store.create(web.clone(), &author("s7")).unwrap();
        let mut drafts = vec![create];
        let (mut off, mut style) = (web.hooks[0].clone(), web.hooks[1].clone());
        off.enabled = false;
        style.part.body = "other".into();
        let owner = Actor::owner_word("J-7").unwrap();
        for (hook, actor) in [(off, owner), (style, Actor::Center)] {
            let edit = Edit::PutHook(hook);
            let change = store.change("web", &edit, &actor, "why", &author("s9"));
            drafts.push(change.unwrap());
        }
        let events = (1..).zip(drafts).map(|(seq, draft)| draft.into_event(seq, "demo"));
        let events = events.collect();
        (store, events)
    }

    /// The first change with `became` rebuilt from `was` by `alter`, with or without the word.
    fn forged(word: bool, alter: impl FnOnce(&mut Vec<Hook>)) -> Result<SystemStore, ReplayError> {
        let mut events = hooked().1;
        events.truncate(2);
        let data = events[1].data.as_mut().unwrap();
        let mut became: System = serde_json::from_value(data["was"].clone()).unwrap();
        alter(&mut became.hooks);
        became.package.version.0 += 1;
        data["became"] = serde_json::to_value(became).unwrap();
        if !word {
            data.as_object_mut().unwrap().remove("owner_word");
        }
        replay(&events)
    }

    fn broken_hook(element: &str, rule: Rule) -> Result<SystemStore, ReplayError> {
        let element = element.into();
        let fault = Fault::Hook(Breach { element, rule });
        Err(ReplayError { seq: 2, fault })
    }

    #[test]
    fn live_hook_changes_replay_to_an_equal_store() {
        let (store, events) = hooked();
        assert_eq!(replay(&events), Ok(store));
    }

    #[test]
    fn live_hook_append_and_removal_replay_to_an_equal_store() {
        let (mut store, mut events) = hooked();
        let append = Edit::PutHook(hook("extra", Class::Quality));
        let remove = Edit::RemoveHook { id: "style".into() };
        for (seq, edit) in (4..).zip([append, remove]) {
            let change = store.change("web", &edit, &Actor::Center, "why", &author("s9"));
            events.push(change.unwrap().into_event(seq, "demo"));
        }
        assert_eq!(replay(&events), Ok(store));
    }

    #[test]
    fn forged_hook_order_is_refused_with_and_without_the_word() {
        for word in [false, true] {
            let swapped = forged(word, |all| all.swap(0, 1));
            assert_eq!(swapped, broken_hook("style", Rule::Reordered));
            let inserted = forged(word, |all| all.insert(1, hook("extra", Class::Quality)));
            assert_eq!(inserted, broken_hook("extra", Rule::Reordered));
        }
    }

    #[test]
    fn a_class_rule_refusal_wins_over_the_hook_order_refusal() {
        let alter = |all: &mut Vec<Hook>| {
            all[0].part.body = "looser".into();
            all.swap(0, 1);
        };
        let no_word = Rule::Refused(ChangeError::OwnerWordRequired);
        assert_eq!(forged(false, alter), broken_hook("scan", no_word));
        assert_eq!(forged(true, alter), broken_hook("style", Rule::Reordered));
    }

    #[test]
    fn forged_in_place_append_and_quality_removal_pass() {
        type Alter = fn(&mut Vec<Hook>);
        let alters: [Alter; 3] = [
            |all| all[1].part.body = "newer".into(),
            |all| all.push(hook("extra", Class::Quality)),
            |all| drop(all.remove(1)),
        ];
        for (row, alter) in alters.into_iter().enumerate() {
            assert!(forged(false, alter).is_ok(), "row {row}");
        }
    }

    #[test]
    fn forged_security_hook_changes_need_the_word() {
        type Alter = fn(&mut Vec<Hook>);
        let alters: [Alter; 4] = [
            |all| all[0].enabled = false,
            |all| all[0].part.body = "looser".into(),
            |all| all[0].class = Class::Quality,
            |all| drop(all.remove(0)),
        ];
        let no_word = Rule::Refused(ChangeError::OwnerWordRequired);
        for (row, alter) in alters.into_iter().enumerate() {
            let result = forged(false, alter);
            assert_eq!(result, broken_hook("scan", no_word.clone()), "row {row}");
        }
        assert!(forged(true, |all| drop(all.remove(0))).is_ok());
    }

    /// "web" with a security guard and a hook of the class, one of them or both switched off.
    fn starting_off(class: Class, guard_off: bool, hook_off: bool) -> System {
        let mut web = system("web");
        web.package.elements[0].class = class;
        web.package.elements[0].topic = Topic::Other;
        web.package.elements[0].enabled = !guard_off;
        let mut scan = hook("scan", class);
        scan.enabled = !hook_off;
        web.hooks = vec![scan];
        web
    }

    #[test]
    fn center_cannot_start_security_switched_off_but_quality_it_can() {
        for (guard_off, hook_off, id) in [(true, false, "secrets"), (false, true, "scan")] {
            let mut store = SystemStore::default();
            let web = starting_off(Class::Security, guard_off, hook_off);
            let refused = store.create(web, &author("s7"));
            assert_eq!(refused, Err(StoreError::OwnerWordRequired(id.into())));
            assert_eq!(store, SystemStore::default());
        }
        let quality = starting_off(Class::Quality, true, true);
        assert!(SystemStore::default().create(quality, &author("s7")).is_ok());
    }

    #[test]
    fn a_refused_security_start_leaves_a_filled_store_unchanged() {
        let mut store = SystemStore::default();
        store.create(system("docs"), &author("s7")).unwrap();
        let before = store.get("docs").cloned();
        for (guard_off, hook_off, id) in [(true, false, "secrets"), (false, true, "scan")] {
            let web = starting_off(Class::Security, guard_off, hook_off);
            let refused = store.create(web, &author("s8"));
            assert_eq!(refused, Err(StoreError::OwnerWordRequired(id.into())));
            assert_eq!(store.names(), ["docs"]);
            // An entry holds both the content and the history.
            assert_eq!(store.get("docs"), before.as_ref());
        }
    }

    #[test]
    fn the_word_starts_security_switched_off_and_replay_needs_it() {
        let mut store = SystemStore::default();
        let web = starting_off(Class::Security, true, true);
        let owner = Actor::owner_word("J-7").unwrap();
        let draft = store.create_with(web, &owner, &author("s7")).unwrap();
        assert_eq!(draft.data["owner_word"], "J-7");
        let mut event = draft.into_event(1, "demo");
        assert_eq!(replay([&event]), Ok(store));
        let refused = |event: &Event, fault| {
            assert_eq!(replay([event]), Err(ReplayError { seq: 1, fault }));
        };
        event.data.as_mut().unwrap()["owner_word"] = json!("");
        refused(&event, Fault::Data("owner_word"));
        event
            .data
            .as_mut()
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("owner_word");
        let fault = Fault::Create(StoreError::OwnerWordRequired("secrets".into()));
        refused(&event, fault);
    }

    #[test]
    fn forged_hook_shapes_are_refused_even_with_the_word() {
        let topic = forged(true, |all| all[0].topic = Topic::Secrets);
        assert_eq!(topic, broken_hook("scan", Rule::Reshaped));
        let disabled = forged(true, |all| {
            let mut extra = hook("extra", Class::Quality);
            extra.enabled = false;
            all.push(extra);
        });
        assert_eq!(disabled, broken_hook("extra", Rule::AddedDisabled));
        let forcing = forged(true, |all| {
            let mut extra = hook("extra", Class::Quality);
            extra.topic = Topic::Secrets;
            all.push(extra);
        });
        let fault = Fault::Invalid(SystemError::Hook {
            id: "extra".into(),
            error: CreateError::SecurityTopicNotQuality,
        });
        assert_eq!(forcing, Err(ReplayError { seq: 2, fault }));
    }

    /// "web" at version 3 with its security guard off, copied by the owner's word, then the copy changed.
    fn copied_by_word() -> (SystemStore, Vec<Event>) {
        let (mut store, mut events) = built();
        let owner = Actor::owner_word("J-8").unwrap();
        let copy = store.copy_system("web", "docs", &owner, &author("s10")).unwrap();
        let edit = Edit::SetLogic("write first".into());
        let change = store.change("docs", &edit, &Actor::Center, "why", &author("s11"));
        for (seq, draft) in (4..).zip([copy, change.unwrap()]) {
            events.push(draft.into_event(seq, "demo"));
        }
        (store, events)
    }

    #[test]
    fn live_copies_replay_to_an_equal_store() {
        let (store, events) = copied_by_word();
        assert_eq!(replay(&events), Ok(store));
        let mut plain = SystemStore::default();
        let create = plain.create(system("web"), &author("s7")).unwrap();
        let copy = plain.copy_system("web", "docs", &Actor::Center, &author("s9"));
        let events = [create.into_event(1, "demo"), copy.unwrap().into_event(2, "demo")];
        assert_eq!(replay(&events), Ok(plain));
    }

    /// The replay of the copy event after `alter` changed its data.
    fn forged_copy(alter: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Result<SystemStore, ReplayError> {
        let mut events = copied_by_word().1;
        events.truncate(4);
        alter(events[3].data.as_mut().unwrap().as_object_mut().unwrap());
        replay(&events)
    }

    fn refused_copy(fault: Fault) -> Result<SystemStore, ReplayError> {
        Err(ReplayError { seq: 4, fault })
    }

    #[test]
    fn copy_events_with_missing_or_unreadable_data_are_refused() {
        for name in ["system", "origin", "content"] {
            let missing = forged_copy(|data| drop(data.remove(name)));
            assert_eq!(missing, refused_copy(Fault::Data(name)));
            let unreadable = forged_copy(|data| data[name] = json!(7));
            assert_eq!(unreadable, refused_copy(Fault::Data(name)));
        }
        let word = forged_copy(|data| data["owner_word"] = json!(""));
        assert_eq!(word, refused_copy(Fault::Data("owner_word")));
    }

    #[test]
    fn forged_copy_origin_and_content_are_refused() {
        let unknown = forged_copy(|data| data["origin"]["system"] = json!("none"));
        assert_eq!(unknown, refused_copy(Fault::UnknownName("none".into())));
        for version in [2, 4] {
            let stale = forged_copy(|data| data["origin"]["version"] = json!(version));
            assert_eq!(stale, refused_copy(Fault::OriginVersion));
        }
        for (key, value) in [("logic", "other"), ("name", "other")] {
            let altered = forged_copy(|data| data["content"][key] = json!(value));
            assert_eq!(altered, refused_copy(Fault::CopyContent));
        }
    }

    #[test]
    fn refused_copy_events_name_the_copy_refusal() {
        let taken = forged_copy(|data| data["system"] = json!("web"));
        let duplicate = CopyError::Refused(StoreError::Duplicate("web".into()));
        assert_eq!(taken, refused_copy(Fault::Copy(duplicate)));
        let no_word = forged_copy(|data| drop(data.remove("owner_word")));
        let required = CopyError::Refused(StoreError::OwnerWordRequired("secrets".into()));
        assert_eq!(no_word, refused_copy(Fault::Copy(required)));
    }

    /// The events of `built` with "web" archived by event 4.
    fn archived_web() -> (SystemStore, Vec<Event>) {
        let (mut store, mut events) = built();
        let draft = store.archive("web", &[], &author("s10")).unwrap();
        events.push(draft.into_event(4, "demo"));
        (store, events)
    }

    #[test]
    fn a_live_archive_replays_to_an_equal_store() {
        let (store, events) = archived_web();
        let replayed = replay(&events).unwrap();
        assert!(replayed.get("web").unwrap().is_archived());
        assert_eq!(replayed, store);
    }

    #[test]
    fn broken_archive_events_are_refused_with_their_seq() {
        let forged = |alter: fn(&mut Value)| {
            let mut events = archived_web().1;
            alter(events[3].data.as_mut().unwrap());
            replay(&events)
        };
        let refused = |fault| Err(ReplayError { seq: 4, fault });
        let missing = forged(|data| *data = json!({}));
        assert_eq!(missing, refused(Fault::Data("system")));
        let unknown = forged(|data| data["system"] = json!("none"));
        let fault = Fault::Archive(ArchiveError::UnknownName("none".into()));
        assert_eq!(unknown, refused(fault));
    }

    fn by(role: Role) -> Who {
        Who {
            role,
            session: None,
            env: None,
            model: None,
        }
    }

    #[test]
    fn an_owner_copy_and_archive_replay_to_an_equal_store() {
        let mut store = SystemStore::default();
        let create = store.create(system("web"), &author("s7")).unwrap();
        let owner = LifeAuthor::new(by(Role::Owner)).unwrap();
        let copy = store.copy_system("web", "docs", &Actor::Center, &owner).unwrap();
        let archive = store.archive("web", &[], &owner).unwrap();
        for draft in [&copy, &archive] {
            assert_eq!(draft.who, by(Role::Owner));
        }
        assert_eq!(store.get("docs").unwrap().history()[0].session, "");
        let drafts = [create, copy, archive];
        let events = (1..).zip(drafts).map(|(seq, draft)| draft.into_event(seq, "demo"));
        let events: Vec<Event> = events.collect();
        assert_eq!(replay(&events), Ok(store));
    }

    #[test]
    fn replay_refuses_the_owner_as_creator_or_changer_and_the_program_everywhere() {
        let events = archived_web().1;
        let copies = copied_by_word().1;
        let rows = [
            (&events, 0, Role::Owner),
            (&events, 1, Role::Owner),
            (&copies, 3, Role::Program),
            (&events, 3, Role::Program),
        ];
        for (events, at, role) in rows {
            let mut forged = events.clone();
            forged[at].who = by(role);
            let seq = forged[at].seq;
            let fault = Fault::Author(AuthorError::Role(role));
            assert_eq!(replay(&forged), Err(ReplayError { seq, fault }));
        }
    }

    #[test]
    fn a_second_archive_is_refused() {
        let mut events = archived_web().1;
        let mut again = events[3].clone();
        again.seq = 5;
        events.push(again);
        let fault = Fault::Archive(ArchiveError::AlreadyArchived("web".into()));
        assert_eq!(replay(&events), Err(ReplayError { seq: 5, fault }));
    }

    #[test]
    fn a_change_after_the_archive_is_refused() {
        let mut events = archived_web().1;
        // The archive moves before the last change, which is valid without it.
        let mut late = events.remove(2);
        late.seq = 5;
        events.push(late);
        let fault = Fault::Archived;
        assert_eq!(replay(&events), Err(ReplayError { seq: 5, fault }));
    }
}
