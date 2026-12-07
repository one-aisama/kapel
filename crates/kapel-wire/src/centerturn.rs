//! Whose turn the central session is: keep it, start the next one on a free connection, or wait (R-141).

use crate::connlimit::limited_connections;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_project::connections::project_connections;
use kapel_sessions::{Entry, Registry, SessionState};

/// A central session as the one that follows refers to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CenterRef {
    pub number: String,
    pub connection: Option<String>,
}

/// What the central session of a project needs now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CenterTurn {
    /// The open session with this number goes on.
    Keep(String),
    /// A new session starts on `connection`; `after` is the one it follows.
    Start {
        connection: String,
        after: Option<CenterRef>,
    },
    /// No connection is free; `until` is the earliest known reset.
    Wait { until: Option<u64> },
    /// The project lists no connection.
    NoConnection,
}

/// The center the program only recorded as `main-<project>[-<n>]`: nothing was launched, so no session event ever.
pub(crate) fn is_placeholder(entry: &Entry, project: &str) -> bool {
    let rest = entry.record.number.strip_prefix("main-");
    let suffix = rest.and_then(|rest| rest.strip_prefix(project));
    let numbered = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    entry.state.is_none() && suffix.is_some_and(|s| s.is_empty() || s.strip_prefix('-').is_some_and(numbered))
}

/// The number of the project's main center among those with no starter: the latest unended one, else the latest ended
/// one; a placeholder only when there is no other.
pub fn main_center(events: &[Recorded], project: &str) -> Option<String> {
    let registry = Registry::from_events(events);
    let created = events.iter().rev().map(Recorded::event);
    created
        .filter(|e| e.kind == "session_created" && e.project == project)
        .filter_map(|e| registry.get(e.who.session.as_deref()?))
        .filter(|e| e.project == project && e.record.role == Role::Center && e.record.started_by.is_none())
        .min_by_key(|e| {
            (
                is_placeholder(e, project),
                e.state.is_some_and(SessionState::is_terminal),
            )
        })
        .map(|e| e.record.number.clone())
}

/// The turn of the central session of `project` at `now_secs`.
pub fn center_turn(events: &[Recorded], project: &str, now_secs: u64) -> CenterTurn {
    let Some(listing) = project_connections(project, events) else {
        return CenterTurn::NoConnection;
    };
    let limited = limited_connections(events, now_secs);
    let registry = Registry::from_events(events);
    let sessions = registry.by_project_role(project, Role::Center);
    let latest = sessions
        .into_iter()
        .rfind(|e| e.record.started_by.is_none() && !is_placeholder(e, project));
    if let Some(entry) = &latest {
        let open = entry.state.is_none_or(|state| !state.is_terminal());
        let connection = entry.record.connection.as_ref();
        if open && connection.is_none_or(|name| !limited.contains_key(name)) {
            return CenterTurn::Keep(entry.record.number.clone());
        }
    }
    let after = latest.map(|e| CenterRef {
        number: e.record.number.clone(),
        connection: e.record.connection.clone(),
    });
    let listed = &listing.connections;
    let named = after.as_ref().and_then(|a| a.connection.as_ref());
    // The latest one again, else the primary; then the following ones in listed order, wrapping.
    let from = |name: &String| listed.iter().position(|c| c == name);
    let at = named.and_then(from).or_else(|| from(&listing.primary)).unwrap_or(0);
    let order = listed[at..].iter().chain(&listed[..at]).map(String::as_str);
    match order.into_iter().find(|name| !limited.contains_key(*name)) {
        Some(name) => CenterTurn::Start {
            connection: name.into(),
            after,
        },
        None => CenterTurn::Wait {
            until: listed
                .iter()
                .filter_map(|name| limited.get(name).copied().flatten())
                .min(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Event, Journal};
    use kapel_project::card::{ProjectCard, ProjectKind, Registration};
    use kapel_project::connections::CONNECTIONS_SET;
    use kapel_project::registry::registration_event;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef, created_event};
    use kapel_system::connection::{Connection, added_event};
    use serde_json::json;

    fn session(number: &str, connection: Option<&str>) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: "d1".into(),
            folder: "f".into(),
            role: Role::Center,
            model: "m".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "s".into(),
                package_version: "1".into(),
            },
            variant: RoleVariant::Orchestrator,
            resumes: None,
            started_by: None,
            connection: connection.map(Into::into),
        }
    }

    fn created(record: &SessionRecord, project: &str) -> Event {
        created_event(record, project).into_event(0)
    }

    /// A central session of "p" that works, and has finished if `done`.
    fn ran(number: &str, connection: Option<&str>, done: bool) -> Vec<Event> {
        let of_session = |kind| {
            let mut event = draft_in("p", kind, Role::Center, None, json!({"is_error": false}));
            event.who.session = Some(number.into());
            event
        };
        let mut events = vec![created(&session(number, connection), "p"), of_session("session_init")];
        events.extend(done.then(|| of_session("session_result")));
        events
    }

    /// The named connections are out of their limit, with the reset (`None` unknown).
    fn limited(rows: &[(&str, Option<u64>)]) -> Vec<Event> {
        let reading = |(name, reset): &(&str, Option<u64>)| {
            let data = json!({"connection": name, "kind": "k", "status": "rejected", "resets_at": reset});
            draft_in("kapel", "rate_limit", Role::Program, None, data)
        };
        rows.iter().map(reading).collect()
    }

    /// Project "p" with connections a, b (primary), c, each on its own login, if `listed`.
    fn journal(name: &str, listed: bool, events: Vec<Event>) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
        let dir = TestDir::new("centerturn", name)?;
        let path = dir.join("journal.jsonl");
        let mut journal = Journal::open(&path)?;
        let card = ProjectCard {
            number: 1,
            name: "p".into(),
            kind: ProjectKind::New,
            package: Version(1),
        };
        let package = Package {
            version: Version(1),
            elements: vec![],
            docs: vec![],
        };
        let owner = draft_in("kapel", "k", Role::Owner, None, json!(null)).who;
        let mut all = vec![registration_event(&Registration { card, package }, owner)?];
        for name in ["a", "b", "c"] {
            let (harness, login, device) = ("h".into(), name.into(), "d1".into());
            all.push(added_event(&Connection {
                name: name.into(),
                harness,
                login,
                device,
            }));
        }
        let data = json!({"connections": ["a", "b", "c"], "primary": "b"});
        all.extend(listed.then(|| draft_in("p", CONNECTIONS_SET, Role::Owner, None, data)));
        for event in all.into_iter().chain(events) {
            journal.append(event)?;
        }
        Ok(kapel_journal::read_all(&path)?.events)
    }

    #[test]
    fn the_turn_follows_the_latest_center_and_the_limits() -> Result<(), Box<dyn std::error::Error>> {
        use CenterTurn::{Keep, NoConnection, Wait};
        let start = |connection: &str, after: Option<(&str, Option<&str>)>| CenterTurn::Start {
            connection: connection.into(),
            after: after.map(|(number, c)| CenterRef {
                number: number.into(),
                connection: c.map(Into::into),
            }),
        };
        let until = |until| Wait { until };
        let all = limited(&[("a", Some(90)), ("b", None), ("c", Some(70))]);
        let mut sub = session("11", Some("a"));
        sub.started_by = Some("10".into());
        let mut worker = session("12", Some("a"));
        worker.role = Role::Executor;
        let others = vec![
            created(&sub, "p"),
            created(&worker, "p"),
            created(&session("13", None), "q"),
        ];
        let rows = [
            ("unlisted", NoConnection, ran("1", Some("a"), false)),
            ("first", start("b", None), vec![]),
            ("first-limited", start("c", None), limited(&[("b", None)])),
            ("open", Keep("1".into()), ran("1", Some("b"), false)),
            (
                "unnamed",
                Keep("1".into()),
                [ran("1", None, false), limited(&[("a", None)])].concat(),
            ),
            ("again", start("a", Some(("1", Some("a")))), ran("1", Some("a"), true)),
            (
                "elsewhere",
                start("b", Some(("1", Some("x")))),
                ran("1", Some("x"), true),
            ),
            (
                "out",
                start("b", Some(("1", Some("a")))),
                [ran("1", Some("a"), false), limited(&[("a", None)])].concat(),
            ),
            (
                "wrap",
                start("a", Some(("1", Some("c")))),
                [ran("1", Some("c"), true), limited(&[("c", None)])].concat(),
            ),
            (
                "skip",
                start("a", Some(("1", Some("b")))),
                [ran("1", Some("b"), true), limited(&[("b", None), ("c", None)])].concat(),
            ),
            (
                "all",
                until(Some(70)),
                [ran("1", Some("a"), true), all.clone()].concat(),
            ),
            (
                "unknown",
                until(None),
                limited(&[("a", None), ("b", None), ("c", None)]),
            ),
            (
                "latest",
                Keep("10".into()),
                [ran("2", Some("a"), true), ran("10", Some("b"), false), others].concat(),
            ),
            (
                "placeholder",
                start("b", None),
                vec![created(&session("main-p", Some("a")), "p")],
            ),
            (
                "placeholder-after",
                start("a", Some(("center-1", Some("a")))),
                [
                    ran("center-1", Some("a"), true),
                    vec![created(&session("main-p-2", None), "p")],
                ]
                .concat(),
            ),
            ("reported", Keep("main-p".into()), ran("main-p", Some("b"), false)),
            (
                "unreported",
                Keep("1".into()),
                vec![created(&session("1", Some("b")), "p")],
            ),
        ];
        for (name, expected, events) in rows {
            let read = journal(name, name != "unlisted", events)?;
            assert_eq!(center_turn(&read, "p", 50), expected, "{name}");
        }
        Ok(())
    }
}
