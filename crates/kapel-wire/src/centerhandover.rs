//! The checks before a next central session of a project starts (R-141).

use crate::centerturn::is_placeholder;
use crate::session::{record_created, registry_of};
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Recorded, Who};
use kapel_model::Role;
use kapel_sessions::{Registry, SessionRecord, created_event};

/// The event that links a finished central session to the one that continues it.
pub const HANDOVER: &str = "center_handover";

/// Why a central session could not be replaced.
#[derive(Debug, thiserror::Error)]
pub enum HandoverError {
    #[error("the new record is not a central session")]
    NotACenter,
    #[error("the new central session names no connection")]
    NoConnection,
    #[error("{0} is not a central session of this project")]
    UnknownPrevious(String),
    #[error("central session {0} is still open")]
    AnotherOpen(String),
    #[error(transparent)]
    Core(#[from] CoreError),
}

fn is_center(rec: &SessionRecord) -> bool {
    rec.role == Role::Center && rec.started_by.is_none()
}

/// The refusals only: nothing is written. `previous` may be open; no other central session of the project may be, a placeholder aside.
fn check_next(
    events: &[Recorded],
    project: &str,
    new: &SessionRecord,
    previous: Option<&str>,
) -> Result<(), HandoverError> {
    if !is_center(new) {
        return Err(HandoverError::NotACenter);
    }
    if new.connection.is_none() {
        return Err(HandoverError::NoConnection);
    }
    let registry = Registry::from_events(events);
    let mut centers = registry.by_project_role(project, Role::Center);
    centers.retain(|e| is_center(&e.record));
    if let Some(number) = previous
        && !centers.iter().any(|e| e.record.number == number)
    {
        return Err(HandoverError::UnknownPrevious(number.into()));
    }
    match another_open(events, project, previous) {
        Some(other) => Err(HandoverError::AnotherOpen(other)),
        None => Ok(()),
    }
}

/// The number of the open central session of the project that blocks a next one: not `previous`, not a placeholder.
pub fn another_open(events: &[Recorded], project: &str, previous: Option<&str>) -> Option<String> {
    let registry = Registry::from_events(events);
    let mut centers = registry.by_project_role(project, Role::Center);
    centers.retain(|e| is_center(&e.record));
    let dropped_unstarted = |number: &str| {
        events
            .iter()
            .map(Recorded::event)
            .any(|e| e.kind == "session_dropped" && e.who.session.as_deref() == Some(number))
    };
    let other = centers.iter().find(|e| {
        let open = match e.state {
            None => !dropped_unstarted(&e.record.number),
            Some(s) => !s.is_terminal(),
        };
        open && Some(e.record.number.as_str()) != previous && !is_placeholder(e, project)
    });
    other.map(|e| e.record.number.clone())
}

/// Starts the next central session of the project; the previous one, if open, is ended in the same batch and linked.
pub fn start_next_center(
    core: &mut Core,
    project: &str,
    new: &SessionRecord,
    previous: Option<&str>,
) -> Result<(), HandoverError> {
    check_next(core.events_after(0), project, new, previous)?;
    let old = match previous {
        Some(number) => registry_of(core).get(number).cloned(),
        None => None,
    };
    core.batch(|core| {
        if let Some(old) = old.as_ref().filter(|e| e.state.is_none_or(|s| !s.is_terminal())) {
            let mut end = created_event(&old.record, project);
            end.kind = "session_dropped".into();
            end.data = serde_json::json!({
                "session": old.record.number,
                "device": old.record.device,
                "connection": old.record.connection,
                "reason": "connection limit",
            });
            let event = end.into_event(core.next_seq()?);
            core.append(event)?;
        }
        record_created(core, new, project)?;
        if let Some(old) = &old {
            let mut link = created_event(&old.record, project);
            link.kind = HANDOVER.into();
            link.who = Who {
                role: Role::Program,
                session: None,
                env: None,
                model: None,
            };
            link.data = serde_json::json!({
                "from": old.record.number,
                "to": new.number,
                "from_connection": old.record.connection,
                "to_connection": new.connection,
            });
            let event = link.into_event(core.next_seq()?);
            core.append(event)?;
        }
        Ok(())
    })
}

/// The (from, to) pairs of the hand-overs of the project, in journal order.
pub fn center_links(events: &[Recorded], project: &str) -> Vec<(String, String)> {
    let text = |data: &serde_json::Value, key: &str| data[key].as_str().map(str::to_owned);
    events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == HANDOVER && e.project == project)
        .filter_map(|e| {
            let data = e.data.as_ref()?;
            Some((text(data, "from")?, text(data, "to")?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::record_created;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionState, SystemRef};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn rec(number: &str, role: Role, by: Option<&str>, connection: Option<&str>) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: "dev-a".into(),
            folder: "f".into(),
            role,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: by.map(Into::into),
            connection: connection.map(Into::into),
        }
    }

    fn center(number: &str, connection: &str) -> SessionRecord {
        rec(number, Role::Center, None, Some(connection))
    }

    #[test]
    fn refusals_table() -> R {
        let dir = TestDir::new("handover", "check")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &center("1", "a"), "p")?;
        record_created(&mut core, &center("2", "a"), "q")?;
        record_created(&mut core, &rec("3", Role::Center, Some("1"), Some("a")), "p")?;
        let rows = [
            (rec("9", Role::Executor, None, Some("b")), Some("1"), "NotACenter"),
            (rec("9", Role::Center, Some("1"), Some("b")), Some("1"), "NotACenter"),
            (rec("9", Role::Center, None, None), Some("1"), "NoConnection"),
            (center("9", "b"), Some("2"), "UnknownPrevious(\"2\")"),
            (center("9", "b"), Some("3"), "UnknownPrevious(\"3\")"),
            (center("9", "b"), None, "AnotherOpen(\"1\")"),
            (center("9", "b"), Some("1"), "Ok"),
        ];
        for (new, previous, expected) in rows {
            let got = match check_next(core.events_after(0), "p", &new, previous) {
                Ok(()) => "Ok".to_string(),
                Err(e) => format!("{e:?}"),
            };
            assert_eq!(got, expected);
        }
        Ok(())
    }

    fn kinds(core: &Core) -> Vec<String> {
        core.events_after(0)
            .iter()
            .map(|e| e.event().kind.clone())
            .filter(|k| k != "core_started")
            .collect()
    }

    fn record_kind(core: &mut Core, rec: &SessionRecord, kind: &str) -> R {
        let mut new = created_event(rec, "p");
        new.kind = kind.into();
        let event = new.into_event(core.next_seq()?);
        core.append(event)?;
        Ok(())
    }

    const ENDED: [&str; 5] = [
        "session_created",
        "session_init",
        "session_dropped",
        "session_created",
        HANDOVER,
    ];

    #[test]
    fn replaces_open_previous() -> R {
        let dir = TestDir::new("handover", "open")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &center("1", "a"), "p")?;
        record_kind(&mut core, &center("1", "a"), "session_init")?;
        start_next_center(&mut core, "p", &center("2", "b"), Some("1"))?;
        assert_eq!(kinds(&core), ENDED);
        let events = &core.events_after(0)[1..];
        let end = events[2].event();
        assert_eq!(end.who.session.as_deref(), Some("1"));
        assert_eq!(end.data.as_ref().ok_or("no data")?["reason"], "connection limit");
        assert_eq!(end.data.as_ref().ok_or("no data")?["connection"], "a");
        let link = events[4].event();
        assert_eq!(link.who.role, Role::Program);
        let data = link.data.as_ref().ok_or("no data")?;
        assert_eq!(
            (
                &data["from"],
                &data["to"],
                &data["from_connection"],
                &data["to_connection"]
            ),
            (&"1".into(), &"2".into(), &"a".into(), &"b".into())
        );
        let registry = registry_of(&core);
        let state = |n: &str| registry.get(n).and_then(|e| e.state);
        assert_eq!(state("1"), Some(SessionState::Dropped));
        assert!(state("2").is_none_or(|s| !s.is_terminal()));
        Ok(())
    }

    #[test]
    fn another_open_names_the_open_other_session_only() -> R {
        let dir = TestDir::new("handover", "another")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &center("1", "a"), "p")?;
        record_created(&mut core, &center("2", "a"), "p")?;
        let named = |core: &Core, previous| another_open(core.events_after(0), "p", previous);
        assert_eq!(named(&core, None), Some("1".into()));
        assert_eq!(named(&core, Some("1")), Some("2".into()));
        record_kind(&mut core, &center("1", "a"), "session_init")?;
        record_kind(&mut core, &center("1", "a"), "session_dropped")?;
        assert_eq!(named(&core, None), Some("2".into()));
        assert_eq!(named(&core, Some("2")), None);
        assert_eq!(another_open(core.events_after(0), "q", None), None);
        Ok(())
    }

    #[test]
    fn unstarted_dropped_center_does_not_block() -> R {
        let dir = TestDir::new("handover", "unstarted")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &center("1", "a"), "p")?;
        assert_eq!(another_open(core.events_after(0), "p", None), Some("1".into()));
        record_kind(&mut core, &center("1", "a"), "session_dropped")?;
        record_created(&mut core, &center("2", "b"), "p")?;
        let events = core.events_after(0);
        assert_eq!(another_open(events, "p", Some("2")), None);
        assert!(check_next(events, "p", &center("2", "b"), Some("2")).is_ok());
        Ok(())
    }

    #[test]
    fn started_center_still_blocks() -> R {
        let dir = TestDir::new("handover", "started")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &center("1", "a"), "p")?;
        record_kind(&mut core, &center("1", "a"), "session_init")?;
        let got = check_next(core.events_after(0), "p", &center("2", "b"), None);
        assert!(matches!(got, Err(HandoverError::AnotherOpen(n)) if n == "1"));
        Ok(())
    }

    #[test]
    fn finished_previous_gets_no_second_end() -> R {
        let dir = TestDir::new("handover", "done")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &center("1", "a"), "p")?;
        record_kind(&mut core, &center("1", "a"), "session_init")?;
        record_kind(&mut core, &center("1", "a"), "session_dropped")?;
        start_next_center(&mut core, "p", &center("2", "b"), Some("1"))?;
        assert_eq!(kinds(&core), ENDED);
        Ok(())
    }

    #[test]
    fn refusal_writes_nothing() -> R {
        let dir = TestDir::new("handover", "refuse")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &center("1", "a"), "p")?;
        let before = kinds(&core);
        let got = start_next_center(&mut core, "p", &center("2", "b"), None);
        assert!(matches!(got, Err(HandoverError::AnotherOpen(_))));
        assert_eq!(kinds(&core), before);
        Ok(())
    }

    #[test]
    fn links_follow_the_handovers() -> R {
        let dir = TestDir::new("handover", "links")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &center("1", "a"), "p")?;
        record_kind(&mut core, &center("1", "a"), "session_init")?;
        start_next_center(&mut core, "p", &center("2", "b"), Some("1"))?;
        start_next_center(&mut core, "p", &center("3", "c"), Some("2"))?;
        let want = [("1", "2"), ("2", "3")].map(|(a, b)| (a.to_string(), b.to_string()));
        assert_eq!(center_links(core.events_after(0), "p"), want);
        assert!(center_links(core.events_after(0), "q").is_empty());
        Ok(())
    }

    #[test]
    fn first_center_gives_no_link() -> R {
        let dir = TestDir::new("handover", "nolink")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        start_next_center(&mut core, "p", &center("1", "a"), None)?;
        assert!(center_links(core.events_after(0), "p").is_empty());
        Ok(())
    }
}
