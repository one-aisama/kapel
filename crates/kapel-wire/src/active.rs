//! Active lines, runs and merges with the session that started each (R-016).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use serde_json::json;

/// What can be active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveKind {
    Line,
    Run,
    Merge,
}

impl ActiveKind {
    fn name(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Run => "run",
            Self::Merge => "merge",
        }
    }
}

/// One active line, run or merge as the journal left it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Active {
    pub kind: ActiveKind,
    pub id: String,
    pub unit: Option<String>,
    pub started_by: String,
}

/// The `active_started` event; `started_by` is the number of the starting session.
pub fn active_started_event(project: &str, kind: ActiveKind, id: &str, unit: Option<&str>, started_by: &str) -> Event {
    draft_in(
        project,
        "active_started",
        Role::Program,
        unit,
        json!({"kind": kind.name(), "id": id, "started_by": started_by}),
    )
}

/// The `active_ended` event.
pub fn active_ended_event(project: &str, kind: ActiveKind, id: &str) -> Event {
    draft_in(
        project,
        "active_ended",
        Role::Program,
        None,
        json!({"kind": kind.name(), "id": id}),
    )
}

/// Appends `active_started`; an empty starter is refused.
pub fn record_active_started(
    core: &mut Core,
    project: &str,
    kind: ActiveKind,
    id: &str,
    unit: Option<&str>,
    started_by: &str,
) -> Result<(), CoreError> {
    if started_by.is_empty() {
        return Err(CoreError::JournalFault(
            "an active item needs the session that started it".into(),
        ));
    }
    core.record(active_started_event(project, kind, id, unit, started_by))
        .map(drop)
}

/// Appends `active_ended`.
pub fn record_active_ended(core: &mut Core, project: &str, kind: ActiveKind, id: &str) -> Result<(), CoreError> {
    core.record(active_ended_event(project, kind, id)).map(drop)
}

/// The items started and not yet ended, in start order.
pub fn active_now(events: &[Recorded]) -> Vec<Active> {
    active_in(events)
}

/// The same for events given one by one, such as the project's events from the index.
pub fn active_in<'a>(events: impl IntoIterator<Item = &'a Recorded>) -> Vec<Active> {
    let mut list: Vec<Active> = Vec::new();
    for rec in events {
        let event = rec.event();
        let Some(data) = event.data.as_ref() else {
            continue;
        };
        let kind = match data.get("kind").and_then(|v| v.as_str()) {
            Some("line") => ActiveKind::Line,
            Some("run") => ActiveKind::Run,
            Some("merge") => ActiveKind::Merge,
            _ => continue,
        };
        let Some(id) = data.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        match event.kind.as_str() {
            "active_started" => list.push(Active {
                kind,
                id: id.to_string(),
                unit: event.unit.clone(),
                started_by: data
                    .get("started_by")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string(),
            }),
            "active_ended" => list.retain(|a| !(a.kind == kind && a.id == id)),
            _ => {}
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn core(name: &str) -> Result<(TestDir, Core), CoreError> {
        let dir = TestDir::new("active", name).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    fn active(kind: ActiveKind, id: &str, unit: Option<&str>, by: &str) -> Active {
        Active {
            kind,
            id: id.into(),
            unit: unit.map(str::to_string),
            started_by: by.into(),
        }
    }

    #[test]
    fn lines_and_a_run_are_listed_with_their_starters() -> Result<(), CoreError> {
        let (_dir, mut core) = core("list")?;
        record_active_started(&mut core, "p", ActiveKind::Line, "L1", Some("U-1"), "3")?;
        record_active_started(&mut core, "p", ActiveKind::Line, "L2", Some("U-2"), "4")?;
        record_active_started(&mut core, "p", ActiveKind::Run, "r1", None, "5")?;
        let got = active_now(core.events_after(1));
        let want = vec![
            active(ActiveKind::Line, "L1", Some("U-1"), "3"),
            active(ActiveKind::Line, "L2", Some("U-2"), "4"),
            active(ActiveKind::Run, "r1", None, "5"),
        ];
        assert_eq!(got, want);
        Ok(())
    }

    #[test]
    fn an_ended_line_is_dropped() -> Result<(), CoreError> {
        let (_dir, mut core) = core("ended")?;
        record_active_started(&mut core, "p", ActiveKind::Line, "L1", None, "3")?;
        record_active_started(&mut core, "p", ActiveKind::Line, "L2", None, "4")?;
        record_active_ended(&mut core, "p", ActiveKind::Line, "L1")?;
        let got = active_now(core.events_after(1));
        assert_eq!(got, vec![active(ActiveKind::Line, "L2", None, "4")]);
        Ok(())
    }

    #[test]
    fn an_empty_starter_is_refused() -> Result<(), CoreError> {
        let (_dir, mut core) = core("empty")?;
        let refused = record_active_started(&mut core, "p", ActiveKind::Merge, "m1", None, "");
        let listed = active_now(core.events_after(1));
        assert!(refused.is_err());
        assert!(listed.is_empty());
        Ok(())
    }

    #[test]
    fn each_event_carries_its_own_project() -> Result<(), CoreError> {
        let (_dir, mut core) = core("projects")?;
        record_active_started(&mut core, "p", ActiveKind::Line, "L1", None, "3")?;
        record_active_started(&mut core, "q", ActiveKind::Line, "L2", None, "4")?;
        record_active_ended(&mut core, "q", ActiveKind::Line, "L2")?;
        record_active_ended(&mut core, "p", ActiveKind::Line, "L1")?;
        let seen: Vec<_> = (core.events_after(1).iter())
            .map(|r| (r.event().kind.as_str(), r.event().project.as_str()))
            .collect();
        let want = [
            ("active_started", "p"),
            ("active_started", "q"),
            ("active_ended", "q"),
            ("active_ended", "p"),
        ];
        assert_eq!(seen, want);
        Ok(())
    }
}
