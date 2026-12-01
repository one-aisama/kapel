//! The session overview: one row for every session, with its state group (R-139).

use kapel_journal::Recorded;
use kapel_model::Role;
use serde_json::Value;

use crate::registry::{Entry, Registry};
use crate::state::SessionState;
use crate::stategroup::{Group, group_of};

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
    registry
        .list()
        .into_iter()
        .map(|entry| row(entry, events, now_ms))
        .collect()
}

fn row(entry: &Entry, events: &[Recorded], now_ms: u64) -> SessionRow {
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
        }
    }

    fn event(record: &SessionRecord, kind: &str, data: Value) -> NewEvent {
        let mut new = created_event(record, "p");
        new.kind = kind.into();
        new.data = data;
        new
    }

    /// Append the events, each with its unit, to a temp journal; their times differ.
    fn journal(name: &str, items: Vec<(NewEvent, Option<&str>)>) -> Vec<Recorded> {
        let path = std::env::temp_dir().join(format!("kapel-overview-{}-{name}.jsonl", std::process::id()));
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
        drop(std::fs::remove_file(&path));
        events
    }

    #[test]
    fn rows_of_every_project_have_role_name_project_age_and_group() {
        let ten = record("10", Role::Center);
        let two = record("2", Role::Executor);
        let events = journal(
            "rows",
            vec![
                (created_event(&ten, "q"), None),
                (created_event(&two, "p"), Some("U-2")),
                (event(&two, "session_init", json!({})), Some("U-9")),
                (created_event(&two, "p"), Some("U-8")),
            ],
        );
        let registry = Registry::from_events(&events);
        let now = events[3].at_ms() + 1000;
        let expected = [
            SessionRow {
                number: "2".into(),
                role: Role::Executor,
                name: "U-2".into(),
                project: "p".into(),
                age_ms: now - events[1].at_ms(),
                state: Some(SessionState::Working),
                group: Group::Working,
            },
            SessionRow {
                number: "10".into(),
                role: Role::Center,
                name: "session 10".into(),
                project: "q".into(),
                age_ms: now - events[0].at_ms(),
                state: None,
                group: Group::Waiting,
            },
        ];
        assert_eq!(session_rows(&registry, &events, now), expected);
        let early = session_rows(&registry, &events, 0);
        assert_eq!(early.iter().map(|r| r.age_ms).collect::<Vec<_>>(), [0, 0]);
        assert!(session_rows(&Registry::default(), &[], now).is_empty());
    }

    #[test]
    fn the_latest_request_of_the_session_itself_decides_the_group() {
        let asking = record("1", Role::Executor);
        let other = record("2", Role::Executor);
        let ask = |r: &SessionRecord, tool: &str| (event(r, "permission_request", json!({"tool": tool})), None);
        let events = journal(
            "latest",
            vec![
                (created_event(&asking, "p"), None),
                (created_event(&other, "p"), None),
                (event(&asking, "session_init", json!({})), None),
                (event(&other, "session_init", json!({})), None),
                ask(&asking, "Bash"),
                (event(&asking, "permission_answered", json!({})), None),
                ask(&asking, QUESTION_TOOL),
                ask(&other, "Bash"),
            ],
        );
        let rows = session_rows(&Registry::from_events(&events), &events, 0);
        let groups: Vec<Group> = rows.iter().map(|r| r.group).collect();
        assert_eq!(groups, [Group::Waiting, Group::NeedsOwner]);
    }
}
