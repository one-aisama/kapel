//! The session overview: one row for every session, with its state group (R-139).

use std::collections::HashMap;

use kapel_journal::Recorded;
use kapel_model::Role;
use serde_json::Value;

use crate::outside::{OutsideSession, SeenSession, outside_sessions};
use crate::registry::{Entry, Registry};
use crate::state::SessionState;
use crate::stategroup::{ALL, Group, group_of};

/// One session of Kapel as the overview shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    pub number: String,
    pub role: Role,
    /// The unit of the session's first session_created event, or "session <number>".
    pub name: String,
    pub project: String,
    /// Time since the first session_created event; 0 when `now_ms` is not after it.
    pub age_ms: u64,
    pub state: Option<SessionState>,
    pub group: Group,
}

/// One row for every session of every project, in the registry's list order.
pub fn session_rows(registry: &Registry, events: &[Recorded], now_ms: u64) -> Vec<SessionRow> {
    let index = index_events(events);
    registry
        .list()
        .into_iter()
        .map(|entry| row(entry, index.get(entry.record.number.as_str()), now_ms))
        .collect()
}

/// What one session's events give the overview row.
#[derive(Debug, Default, PartialEq, Eq)]
struct Seen<'a> {
    /// The unit and time of the first session_created event.
    created: Option<(Option<&'a str>, u64)>,
    /// The tool of the latest permission_request event, if it names one.
    open_tool: Option<&'a str>,
}

/// One pass over the events: per session number, the first session_created and the latest request.
fn index_events(events: &[Recorded]) -> HashMap<&str, Seen<'_>> {
    let mut index: HashMap<&str, Seen> = HashMap::new();
    for recorded in events {
        let event = recorded.event();
        let Some(number) = event.who.session.as_deref() else {
            continue;
        };
        match event.kind.as_str() {
            "session_created" => {
                let seen = index.entry(number).or_default();
                seen.created.get_or_insert((event.unit.as_deref(), recorded.at_ms()));
            }
            "permission_request" => {
                let tool = event.data.as_ref().and_then(|data| data.get("tool"));
                index.entry(number).or_default().open_tool = tool.and_then(Value::as_str);
            }
            _ => {}
        }
    }
    index
}

/// Kapel's sessions by state group, and apart from them the sessions from outside (R-009).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overview {
    /// All four groups in display order, empty ones too.
    pub groups: Vec<(Group, Vec<SessionRow>)>,
    pub outside: Vec<OutsideSession>,
}

/// The rows of `session_rows` split by group, except that a waiting session with a turn result
/// after its latest permission request takes the finished or error state and that state's group.
/// The outside sessions are in no group.
pub fn sessions_by_state(registry: &Registry, events: &[Recorded], seen: &[SeenSession], now_ms: u64) -> Overview {
    let mut rows = session_rows(registry, events, now_ms);
    for row in &mut rows {
        if let Some(state) = ended_turn(row, events) {
            row.state = Some(state);
            row.group = group_of(row.state, row.role, None);
        }
    }
    let of = |group| rows.iter().filter(|r| r.group == group).cloned().collect();
    Overview {
        groups: ALL.into_iter().map(|group| (group, of(group))).collect(),
        outside: outside_sessions(registry, seen),
    }
}

/// The state a waiting row ended in: its journal holds a turn result after its latest
/// permission request, which the registry rejects when no answer was journalled.
fn ended_turn(row: &SessionRow, events: &[Recorded]) -> Option<SessionState> {
    use SessionState as S;
    if !matches!(row.state, Some(S::WaitingPermission | S::WaitingAnswer)) {
        return None;
    }
    let result = events
        .iter()
        .rev()
        .map(Recorded::event)
        .filter(|e| e.who.session.as_deref() == Some(row.number.as_str()))
        .take_while(|e| e.kind != "permission_request")
        .find(|e| e.kind == "session_result")?;
    let is_error = result.data.as_ref().and_then(|data| data.get("is_error"));
    Some(if is_error == Some(&Value::Bool(true)) {
        S::Error
    } else {
        S::Finished
    })
}

fn row(entry: &Entry, seen: Option<&Seen>, now_ms: u64) -> SessionRow {
    let number = entry.record.number.as_str();
    let created = seen.and_then(|s| s.created);
    SessionRow {
        number: number.into(),
        role: entry.record.role,
        name: created
            .and_then(|(unit, _)| unit)
            .map_or_else(|| format!("session {number}"), Into::into),
        project: entry.project.clone(),
        age_ms: created.map_or(0, |(_, at)| now_ms.saturating_sub(at)),
        state: entry.state,
        group: group_of(entry.state, entry.record.role, seen.and_then(|s| s.open_tool)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{Effort, Permissions, RoleVariant, SystemRef};
    use crate::record::SessionRecord;
    use crate::registry::created_event;
    use crate::stategroup::QUESTION_TOOL;
    use crate::stream::NewEvent;
    use kapel_journal::Journal;
    use serde_json::json;

    fn record(number: &str, role: Role) -> SessionRecord {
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
            started_by: None,
            connection: None,
        }
    }

    fn event(record: &SessionRecord, kind: &str, data: Value) -> NewEvent {
        let mut new = created_event(record, "p");
        new.kind = kind.into();
        new.data = data;
        new
    }

    /// Append the events, each with its unit, to a temp journal; their times differ.
    fn journal(items: Vec<(NewEvent, Option<&str>)>) -> Vec<Recorded> {
        let file = format!(
            "kapel-overview-{}-{:?}.jsonl",
            std::process::id(),
            std::thread::current().id()
        );
        let path = std::env::temp_dir().join(file);
        drop(std::fs::remove_file(&path));
        let mut journal = Journal::open(&path).unwrap();
        let events = items
            .into_iter()
            .zip(1u64..)
            .map(|((new, unit), seq)| {
                std::thread::sleep(std::time::Duration::from_millis(2));
                let mut event = new.into_event(seq);
                event.unit = unit.map(Into::into);
                journal.append(event).unwrap()
            })
            .collect();
        drop(journal);
        drop(std::fs::remove_file(&path));
        events
    }

    #[test]
    fn rows_of_every_project_have_role_name_project_age_and_group() {
        let ten = record("10", Role::Center);
        let two = record("2", Role::Executor);
        let ask = |r: &SessionRecord, tool: &str| (event(r, "permission_request", json!({"tool": tool})), None);
        let events = journal(vec![
            (created_event(&ten, "q"), None),
            (created_event(&two, "p"), Some("U-2")),
            (created_event(&two, "p"), Some("U-8")),
            (event(&ten, "session_init", json!({})), Some("U-9")),
            (event(&two, "session_init", json!({})), None),
            ask(&two, "Bash"),
            (event(&two, "permission_answered", json!({})), None),
            ask(&two, QUESTION_TOOL),
            // The later request of another session does not count for session 2.
            ask(&ten, "Bash"),
        ]);
        let registry = Registry::from_events(&events);
        let now = events[8].at_ms() + 1000;
        let expected = [
            SessionRow {
                number: "2".into(),
                role: Role::Executor,
                name: "U-2".into(),
                project: "p".into(),
                age_ms: now - events[1].at_ms(),
                state: Some(SessionState::WaitingPermission),
                group: Group::Waiting,
            },
            SessionRow {
                number: "10".into(),
                role: Role::Center,
                name: "session 10".into(),
                project: "q".into(),
                age_ms: now - events[0].at_ms(),
                state: Some(SessionState::WaitingPermission),
                group: Group::NeedsOwner,
            },
        ];
        assert_eq!(session_rows(&registry, &events, now), expected);
        let early = session_rows(&registry, &events, 0);
        assert_eq!(early.iter().map(|r| r.age_ms).collect::<Vec<_>>(), [0, 0]);
        assert!(session_rows(&Registry::default(), &[], now).is_empty());
    }

    /// The groups with the session numbers in each.
    fn numbers(overview: &Overview) -> Vec<(Group, Vec<&str>)> {
        let groups = overview.groups.iter();
        groups
            .map(|(group, rows)| (*group, rows.iter().map(|r| r.number.as_str()).collect()))
            .collect()
    }

    #[test]
    fn sessions_are_grouped_by_state_in_display_order() {
        let [done, idle, busy, asks, also] = ["1", "2", "3", "4", "5"].map(|n| record(n, Role::Executor));
        let step = |r: &SessionRecord, kind: &str| (event(r, kind, json!({"tool": "Bash"})), None);
        let events = journal(vec![
            (created_event(&done, "p"), None),
            step(&done, "session_init"),
            step(&done, "session_result"),
            (created_event(&idle, "p"), None),
            (created_event(&busy, "p"), None),
            step(&busy, "session_init"),
            (created_event(&asks, "p"), None),
            step(&asks, "session_init"),
            step(&asks, "permission_request"),
            (created_event(&also, "p"), None),
            step(&also, "session_init"),
        ]);
        let registry = Registry::from_events(&events);
        let now = events[10].at_ms() + 1000;
        let overview = sessions_by_state(&registry, &events, &[], now);
        let expected = [
            (Group::NeedsOwner, vec!["4"]),
            (Group::Working, vec!["3", "5"]),
            (Group::Waiting, vec!["2"]),
            (Group::Finished, vec!["1"]),
        ];
        assert_eq!(numbers(&overview), expected);
        let rows = session_rows(&registry, &events, now);
        for (group, grouped) in &overview.groups {
            assert!(grouped.iter().eq(rows.iter().filter(|r| r.group == *group)));
        }
        assert!(overview.outside.is_empty());
    }

    #[test]
    fn outside_sessions_are_apart_and_an_empty_journal_has_empty_groups() {
        let own = record("1", Role::Executor);
        let events = journal(vec![
            (created_event(&own, "p"), None),
            (event(&own, "session_init", json!({"harness_session": "h-own"})), None),
        ]);
        let registry = Registry::from_events(&events);
        let seen = ["h-own", "h-far"].map(|id| SeenSession {
            session_id: Some(id.into()),
            cwd: "f".into(),
            kind: "interactive".into(),
            started_at: 1,
            pid: Some(10),
            name: None,
            state: None,
            status: None,
        });
        let overview = sessions_by_state(&registry, &events, &seen, 0);
        assert_eq!(overview.outside, outside_sessions(&registry, &seen));
        let ids: Vec<Option<&str>> = overview.outside.iter().map(|s| s.harness_id.as_deref()).collect();
        assert_eq!(ids, [Some("h-far")]);
        let mut expected = ALL.map(|group| (group, Vec::new()));
        expected[1].1.push("1");
        assert_eq!(numbers(&overview), expected);
        let empty = sessions_by_state(&Registry::default(), &journal(vec![]), &[], 0);
        assert_eq!(empty.groups, ALL.map(|group| (group, Vec::new())));
        assert!(empty.outside.is_empty());
    }

    #[test]
    fn a_turn_result_after_the_latest_request_finishes_a_waiting_session() {
        let [ok, failed, again, asks, other] = ["1", "2", "3", "4", "5"].map(|n| record(n, Role::Executor));
        let step = |r: &SessionRecord, kind: &str, is_error: bool| {
            (event(r, kind, json!({"tool": "Bash", "is_error": is_error})), None)
        };
        let mut items = Vec::new();
        for r in [&ok, &failed, &again, &asks, &other] {
            items.push((created_event(r, "p"), None));
            items.push(step(r, "session_init", false));
        }
        items.extend([
            step(&ok, "permission_request", false),
            step(&ok, "session_result", false),
            step(&failed, "permission_request", false),
            step(&failed, "session_result", true),
            step(&again, "permission_request", false),
            step(&again, "session_result", false),
            step(&again, "permission_request", false),
            step(&asks, "permission_request", false),
            step(&other, "session_result", false),
        ]);
        let events = journal(items);
        let registry = Registry::from_events(&events);
        let overview = sessions_by_state(&registry, &events, &[], 0);
        let expected = [
            (Group::NeedsOwner, vec!["3", "4"]),
            (Group::Working, vec![]),
            (Group::Waiting, vec![]),
            (Group::Finished, vec!["1", "2", "5"]),
        ];
        assert_eq!(numbers(&overview), expected);
        let states: Vec<_> = overview.groups[3].1.iter().map(|r| r.state).collect();
        let finished = Some(SessionState::Finished);
        assert_eq!(states, [finished, Some(SessionState::Error), finished]);
        let waiting = Some(SessionState::WaitingPermission);
        assert!(overview.groups[0].1.iter().all(|r| r.state == waiting));
    }

    /// The per-session scan the index replaced.
    fn scanned_row(entry: &Entry, events: &[Recorded], now_ms: u64) -> SessionRow {
        let number = entry.record.number.as_str();
        let mut own = events
            .iter()
            .filter(|r| r.event().who.session.as_deref() == Some(number));
        let created = own.clone().find(|r| r.event().kind == "session_created");
        let open_tool = own
            .rfind(|r| r.event().kind == "permission_request")
            .and_then(|r| r.event().data.as_ref())
            .and_then(|data| data.get("tool"))
            .and_then(Value::as_str);
        SessionRow {
            number: number.into(),
            role: entry.record.role,
            name: created
                .and_then(|r| r.event().unit.clone())
                .unwrap_or_else(|| format!("session {number}")),
            project: entry.project.clone(),
            age_ms: created.map_or(0, |r| now_ms.saturating_sub(r.at_ms())),
            state: entry.state,
            group: group_of(entry.state, entry.record.role, open_tool),
        }
    }

    #[test]
    fn the_index_holds_the_first_creation_and_latest_request_and_rows_match_the_scan() {
        let [one, two, three, four] = ["1", "2", "3", "4"].map(|n| record(n, Role::Executor));
        let ask = |r: &SessionRecord, data: Value| (event(r, "permission_request", data), None);
        let events = journal(vec![
            (created_event(&one, "p"), Some("U-1")),
            (created_event(&two, "p"), None),
            ask(&one, json!({"tool": "Bash"})),
            (created_event(&one, "p"), Some("U-late")),
            ask(&two, json!({"tool": "Read"})),
            ask(&one, json!({"tool": QUESTION_TOOL})),
            (event(&three, "session_init", json!({})), None),
            (created_event(&four, "p"), Some("U-4")),
            ask(&four, json!({"tool": "Bash"})),
            ask(&four, json!({})),
            (event(&one, "session_init", json!({})), None),
        ]);
        let index = index_events(&events);
        let first = |n: usize, unit| Some((unit, events[n].at_ms()));
        let seen = |created, open_tool| Seen { created, open_tool };
        assert_eq!(index["1"], seen(first(0, Some("U-1")), Some(QUESTION_TOOL)));
        assert_eq!(index["2"], seen(first(1, None), Some("Read")));
        assert!(!index.contains_key("3"));
        assert_eq!(index["4"], seen(first(7, Some("U-4")), None));
        assert_eq!(index.len(), 3);
        let registry = Registry::from_events(&events);
        let now = events[10].at_ms() + 1000;
        let rows = session_rows(&registry, &events, now);
        let scanned: Vec<_> = registry
            .list()
            .into_iter()
            .map(|e| scanned_row(e, &events, now))
            .collect();
        assert_eq!(rows, scanned);
        assert_eq!(rows.len(), 3);
    }
}
