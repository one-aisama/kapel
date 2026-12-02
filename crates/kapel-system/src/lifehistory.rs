//! The history of one system's life read from the journal: creation, changes, copies, archive (R-136, R-084).

use kapel_journal::Event;
use serde_json::Value;

/// One journal event in the life of a system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifeRow {
    pub seq: u64,
    pub session: Option<String>,
    pub what: LifeWhat,
}

/// What happened to the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LifeWhat {
    Created,
    /// The system was made as a copy of this one, at that version.
    CopiedFrom {
        system: String,
        version: u32,
    },
    Changed {
        version: u32,
        why: String,
    },
    /// This new system was made as a copy of it.
    CopiedTo {
        system: String,
    },
    Archived,
}

/// The rows of the named system, in journal order.
pub fn life_history<'a>(events: impl IntoIterator<Item = &'a Event>, name: &str) -> Vec<LifeRow> {
    let rows = events.into_iter().filter_map(|event| {
        let what = what_happened(&event.kind, event.data.as_ref()?, name)?;
        Some(LifeRow {
            seq: event.seq,
            session: event.who.session.clone(),
            what,
        })
    });
    rows.collect()
}

/// `None` for another kind, another system or unreadable data.
fn what_happened(kind: &str, data: &Value, name: &str) -> Option<LifeWhat> {
    let system = data.get("system")?.as_str()?;
    let own = system == name;
    match kind {
        "system_created" if own => Some(LifeWhat::Created),
        "system_changed" if own => Some(LifeWhat::Changed {
            version: version(data.pointer("/became/package/version")?)?,
            why: data.get("why")?.as_str()?.into(),
        }),
        "system_copied" => {
            let origin = data.get("origin")?;
            let source = origin.get("system")?.as_str()?;
            let version = version(origin.get("version")?)?;
            if own {
                let system = source.into();
                Some(LifeWhat::CopiedFrom { system, version })
            } else {
                let system = system.into();
                (source == name).then_some(LifeWhat::CopiedTo { system })
            }
        }
        "system_archived" if own => Some(LifeWhat::Archived),
        _ => None,
    }
}

fn version(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Edit;
    use crate::store::SystemStore;
    use crate::store::tests::{author, system};
    use kapel_env::change::Actor;
    use serde_json::json;

    /// "web" and "api" created, "web" changed, copied into "docs" and archived.
    fn lived() -> Vec<Event> {
        let mut store = SystemStore::default();
        let create = store.create(system("web"), &author("s7")).unwrap();
        let other = store.create(system("api"), &author("s7")).unwrap();
        let edit = Edit::SetLogic("test first".into());
        let change = store.change("web", &edit, &Actor::Center, "clearer", &author("s8"));
        let copy = store.copy_system("web", "docs", &Actor::Center, &author("s9"));
        let archive = store.archive("web", &[], &author("s10"));
        let drafts = [create, other, change.unwrap(), copy.unwrap(), archive.unwrap()];
        let events = (1..).zip(drafts).map(|(seq, draft)| draft.into_event(seq, "demo"));
        events.collect()
    }

    fn row(seq: u64, session: &str, what: LifeWhat) -> LifeRow {
        let session = Some(session.into());
        LifeRow { seq, session, what }
    }

    #[test]
    fn source_history_lists_the_change_the_copy_and_the_archive() {
        let changed = LifeWhat::Changed {
            version: 2,
            why: "clearer".into(),
        };
        let copied = LifeWhat::CopiedTo { system: "docs".into() };
        let expected = [
            row(1, "s7", LifeWhat::Created),
            row(3, "s8", changed),
            row(4, "s9", copied),
            row(5, "s10", LifeWhat::Archived),
        ];
        assert_eq!(life_history(&lived(), "web"), expected);
    }

    #[test]
    fn copy_history_names_its_origin() {
        let from = LifeWhat::CopiedFrom {
            system: "web".into(),
            version: 2,
        };
        assert_eq!(life_history(&lived(), "docs"), [row(4, "s9", from)]);
    }

    #[test]
    fn other_kinds_and_unreadable_data_give_no_row() {
        let events = lived();
        let mut other = events[0].clone();
        other.kind = "unit_started".into();
        assert_eq!(life_history([&other], "web"), []);
        let broken = [
            (0, "/system", json!(7)),
            (2, "/why", json!(7)),
            (2, "/became/package/version", json!(u64::MAX)),
            (3, "/origin/version", json!("2")),
            (3, "/origin/system", json!(7)),
        ];
        for (index, field, value) in broken {
            let mut event = events[index].clone();
            *event.data.as_mut().unwrap().pointer_mut(field).unwrap() = value;
            assert_eq!(life_history([&event], "web"), [], "{field}");
        }
        let mut empty = events[4].clone();
        empty.data = None;
        assert_eq!(life_history([&empty], "web"), []);
    }
}
