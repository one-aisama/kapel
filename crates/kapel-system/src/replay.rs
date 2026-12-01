//! The store rebuilt from its journal events, refusing any broken one (R-012, R-099).

use kapel_env::change::Actor;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::record::{Author, AuthorError};
use crate::replayguard::{Breach, recheck};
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
}

/// Builds the store from the system events, in the given order; other kinds are skipped.
pub fn replay<'a>(events: impl IntoIterator<Item = &'a kapel_journal::Event>) -> Result<SystemStore, ReplayError> {
    let mut store = SystemStore::default();
    for event in events {
        let apply = match event.kind.as_str() {
            "system_created" => created,
            "system_changed" => changed,
            _ => continue,
        };
        let broken = |fault| ReplayError { seq: event.seq, fault };
        let author = Author::new(event.who.clone()).map_err(|e| broken(Fault::Author(e)))?;
        let data = event.data.as_ref().unwrap_or(&Value::Null);
        apply(&mut store, data, &author).map_err(broken)?;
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

fn created(store: &mut SystemStore, data: &Value, author: &Author) -> Result<(), Fault> {
    let content: System = field(data, "content")?;
    if field::<String>(data, "system")? != content.name {
        return Err(Fault::Data("system"));
    }
    store.create(content, author).map_err(Fault::Create)?;
    Ok(())
}

fn changed(store: &mut SystemStore, data: &Value, author: &Author) -> Result<(), Fault> {
    let name: String = field(data, "system")?;
    let (was, became): (System, System) = (field(data, "was")?, field(data, "became")?);
    let entry = store.entries.get_mut(&name);
    let entry = entry.ok_or_else(|| Fault::UnknownName(name.clone()))?;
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
    recheck(&entry.system.package, &became.package, &actor(data)?).map_err(Fault::Guard)?;
    entry.history.push(Revision {
        system: became.clone(),
        // `Author::new` guarantees a session.
        session: author.who().session.clone().unwrap_or_default(),
    });
    entry.system = became;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Edit;
    use crate::store::tests::{author, system};
    use kapel_env::change::Change;
    use kapel_journal::Event;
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
}
