//! The sessions of each project: the tree of active ones and the journal of finished ones (R-126, R-139).

use kapel_journal::{Event, Recorded};
use kapel_link::projects::SessionDetails;
use kapel_link::{ContextUse, FinishedSession, ProjectSessions, SessionNode, SessionState};
use kapel_metrics::kind::CONTEXT_USE;
use kapel_model::Role;
use kapel_sessions::{Entry, Group, Overview, Registry, SessionRow, sessions_by_state, state};
use std::collections::{BTreeMap, BTreeSet};

/// The sessions of one project.
pub fn project_sessions(events: &[Recorded], project: &str, now_ms: u64) -> ProjectSessions {
    let registry = Registry::from_events(events);
    let overview = sessions_by_state(&registry, events, &[], now_ms);
    of_project(&registry, &overview, events, project)
}

/// The sessions of every project that has any, ordered by project name.
pub fn all_sessions(events: &[Recorded], now_ms: u64) -> Vec<ProjectSessions> {
    let registry = Registry::from_events(events);
    let overview = sessions_by_state(&registry, events, &[], now_ms);
    let projects: BTreeSet<&str> = registry.list().iter().map(|e| e.project.as_str()).collect();
    let of = |project| of_project(&registry, &overview, events, project);
    projects.into_iter().map(of).collect()
}

/// A session of the registry with its overview row.
type Pair<'a> = (&'a Entry, &'a SessionRow);

fn of_project(registry: &Registry, overview: &Overview, events: &[Recorded], project: &str) -> ProjectSessions {
    let own = registry.list().into_iter().filter(|entry| entry.project == project);
    let rows = || overview.groups.iter().flat_map(|(_, rows)| rows);
    let pairs = own.filter_map(|e| Some((e, rows().find(|row| row.number == e.record.number)?)));
    let (done, active): (Vec<Pair>, Vec<Pair>) = pairs.partition(|(_, row)| row.group == Group::Finished);
    let numbers: BTreeSet<_> = active.iter().map(|(_, row)| Some(row.number.as_str())).collect();
    let is_root = |(entry, _): &Pair| !numbers.contains(&entry.record.started_by.as_deref());
    let mut roots: Vec<Pair> = active.iter().copied().filter(is_root).collect();
    roots.sort_by_key(|(entry, _)| entry.record.role != Role::Center);
    // A later report of a session replaces its earlier one.
    let reports = events.iter().map(Recorded::event);
    let reports = reports.filter(|e| e.kind == CONTEXT_USE && e.project == project);
    let contexts: Contexts = reports.filter_map(context_use).collect();
    let mut done: BTreeMap<&str, Pair> = done.into_iter().map(|p| (p.1.number.as_str(), p)).collect();
    // Backwards through the journal, the first event met of a session is its last: newest first.
    let finished = events.iter().rev().filter_map(|last| {
        let (entry, row) = done.remove(last.event().who.session.as_deref()?)?;
        let ended = match row.state {
            Some(state::SessionState::Error) => "error",
            Some(state::SessionState::Dropped) => "dropped",
            _ => "finished",
        };
        Some(FinishedSession {
            number: row.number.clone(),
            name: row.name.clone(),
            at_ms: last.at_ms(),
            details: details(entry),
            ended: ended.into(),
        })
    });
    ProjectSessions {
        project: project.into(),
        active: roots.into_iter().map(|root| node(root, &active, &contexts)).collect(),
        finished: finished.collect(),
        outside: Vec::new(),
    }
}

/// The latest context report of each session, by session number.
type Contexts<'a> = BTreeMap<&'a str, ContextUse>;

fn context_use(event: &Event) -> Option<(&str, ContextUse)> {
    let number = |key| event.data.as_ref()?.get(key)?.as_u64();
    let context = ContextUse {
        used: number("used")?,
        available: number("available")?,
    };
    Some((event.who.session.as_deref()?, context))
}

fn node((entry, row): Pair, active: &[Pair], contexts: &Contexts) -> SessionNode {
    let number = row.number.as_str();
    let children = active
        .iter()
        .filter(|(child, _)| child.record.started_by.as_deref() == Some(number));
    SessionNode {
        number: number.into(),
        name: row.name.clone(),
        state: match row.group {
            Group::NeedsOwner => SessionState::NeedsOwner,
            Group::Working => SessionState::Working,
            Group::Waiting => SessionState::Waiting,
            Group::Finished => SessionState::Finished,
        },
        context: contexts.get(number).cloned(),
        age_ms: row.age_ms,
        notification: (row.group == Group::NeedsOwner).then(|| format!("session/{number}")),
        children: children.map(|child| node(*child, active, contexts)).collect(),
        details: details(entry),
    }
}

fn details(Entry { record, .. }: &Entry) -> SessionDetails {
    let word = |value: serde_json::Result<serde_json::Value>| {
        let value = value.ok();
        value.as_ref().and_then(|v| v.as_str()).unwrap_or_default().to_owned()
    };
    SessionDetails {
        device: record.device.clone(),
        folder: record.folder.clone(),
        model: record.model.clone(),
        effort: word(serde_json::to_value(record.effort)),
        role: word(serde_json::to_value(record.role)),
        permissions: word(serde_json::to_value(record.permissions)),
        parent: record.started_by.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use serde_json::json;

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Records an event of session `number`; every event carries the record, read from session_created.
    fn put(core: &mut Core, project: &str, number: &str, kind: &str, parent: Option<&str>, role: &str) -> R {
        let data = json!({
            "number": number, "device": "d", "folder": "f", "role": role, "model": "m",
            "effort": "low", "permissions": "accept_edits", "variant": "executor",
            "system": {"name": "web", "package_version": "1"}, "started_by": parent,
        });
        let who = json!({"role": role, "session": number});
        let event = json!({"seq": 0, "kind": kind, "project": project, "who": who, "data": data});
        Ok(core.record(serde_json::from_value(event)?).map(drop)?)
    }

    /// The numbers of a tree, each with its children in parentheses.
    fn shape(nodes: &[SessionNode]) -> String {
        let one = |n: &SessionNode| format!("{}({})", n.number, shape(&n.children));
        nodes.iter().map(one).collect()
    }

    #[test]
    fn sessions_are_a_tree_under_their_center_and_finished_ones_are_apart() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-tree-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let sessions = [
            ("p", "1", "executor", None),
            ("p", "2", "center", None),
            ("p", "3", "executor", Some("2")),
            ("p", "4", "executor", Some("3")),
            ("p", "5", "executor", Some("2")),
            // Its parent is finished, so it is a root.
            ("p", "6", "executor", Some("5")),
            ("p", "7", "executor", Some("2")),
            ("q", "8", "center", None),
            // Its parent is of another project, so it is a root.
            ("q", "9", "executor", Some("2")),
        ];
        for (project, number, role, parent) in sessions {
            put(&mut core, project, number, "session_created", parent, role)?;
            put(&mut core, project, number, "session_init", parent, role)?;
        }
        put(&mut core, "q", "9", "permission_request", None, "executor")?;
        put(&mut core, "p", "7", "session_dropped", None, "executor")?;
        put(&mut core, "p", "5", "session_start_rejected", None, "executor")?;
        let events = core.events_after(0);
        let all = all_sessions(events, 0);
        let shapes: Vec<_> = all.iter().map(|p| (p.project.as_str(), shape(&p.active))).collect();
        assert_eq!(shapes, [("p", "2(3(4()))1()6()".into()), ("q", "8()9()".into())]);
        assert_eq!(project_sessions(events, "p", 0), all[0]);
        let ended: Vec<_> = all[0].finished.iter().map(|s| (&*s.number, &*s.ended)).collect();
        assert_eq!(ended, [("5", "error"), ("7", "dropped")]);
        assert_eq!(all[0].finished[0].at_ms, events.last().map_or(0, Recorded::at_ms));
        assert!(all[1].finished.is_empty());
        let asks = &all[1].active[1];
        assert_eq!(asks.state, SessionState::NeedsOwner);
        assert_eq!(asks.notification.as_deref(), Some("session/9"));
        assert_eq!(all[1].active[0].notification, None);
        assert_eq!(asks.details.effort, "low");
        assert_eq!(asks.details.role, "executor");
        assert_eq!(asks.details.permissions, "accept_edits");
        assert_eq!(all[1].active[0].details.role, "center");
        assert_eq!(asks.details.parent.as_deref(), Some("2"));
        Ok(())
    }

    #[test]
    fn context_is_the_latest_report_of_the_session_in_its_project() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-context-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for number in ["1", "2"] {
            put(&mut core, "p", number, "session_created", None, "center")?;
            put(&mut core, "p", number, "session_init", None, "center")?;
        }
        for (project, number, used) in [("p", "1", 10), ("p", "1", 20), ("q", "2", 30)] {
            let who = json!({"role": "center", "session": number});
            let data = json!({"used": used, "available": 100});
            let event = json!({"seq": 0, "kind": "context_use", "project": project, "who": who, "data": data});
            core.record(serde_json::from_value(event)?)?;
        }
        let sessions = project_sessions(core.events_after(0), "p", 0);
        let contexts: Vec<_> = sessions
            .active
            .iter()
            .map(|n| (&*n.number, n.context.clone()))
            .collect();
        let latest = ContextUse {
            used: 20,
            available: 100,
        };
        assert_eq!(contexts, [("1", Some(latest)), ("2", None)]);
        Ok(())
    }
}
