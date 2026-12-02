//! What an archive stops: give-out, open sessions and queued runs (R-134).

use crate::archive::archived;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_runs::list::Run;
use kapel_runs::run::RunId;
use kapel_sessions::{NewEvent, Registry, created_event};
use serde_json::json;

/// Whether the project gets new give-outs: not while it is archived.
pub fn gives_out(project: &str, events: &[Recorded]) -> bool {
    !archived(project, events)
}

/// The program's events that close the open sessions of an archived project, for the caller to append.
pub fn closing_events(project: &str, events: &[Recorded]) -> Vec<NewEvent> {
    if !archived(project, events) {
        return Vec::new();
    }
    Registry::from_events(events)
        .list()
        .into_iter()
        .filter(|entry| entry.project == project && !entry.state.is_some_and(|state| state.is_terminal()))
        .map(|entry| {
            let record = &entry.record;
            let kind = match entry.state {
                Some(_) => "session_dropped",
                None => "session_start_rejected",
            };
            let mut event = created_event(record, project);
            event.kind = kind.into();
            event.who.role = Role::Program;
            event.who.model = None;
            event.data = json!({"reason": "project_archived", "session": record.number, "device": record.device});
            event
        })
        .collect()
}

/// The waiting runs an archived project takes out of the queue, in queue order, for the caller to cancel.
pub fn runs_to_leave(project: &str, events: &[Recorded], queued: &[Run]) -> Vec<RunId> {
    if !archived(project, events) {
        return Vec::new();
    }
    queued
        .iter()
        .filter(|run| run.project.0 == project)
        .map(|run| run.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{archive_project, return_project};
    use crate::card::{ProjectKind, register};
    use crate::registry::registration_event;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Journal, Who, read_all};
    use kapel_runs::run::{ProjectId, Requirements, RunKind};
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SessionState, SystemRef};

    fn session(number: &str) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: "dev-a".into(),
            folder: "f".into(),
            role: Role::Executor,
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

    fn run(id: u64, project: &str) -> Run {
        Run {
            id: RunId(id),
            project: ProjectId(project.into()),
            kind: RunKind::Short,
            requirements: Requirements::default(),
            enqueued_at: id,
        }
    }

    #[test]
    fn an_archive_stops_only_its_own_project_until_the_return() -> Result<(), Box<dyn std::error::Error>> {
        let owner = || Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let package = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        let dir = std::env::temp_dir().join(format!("kapel-project-effects-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("journal.jsonl");
        let _ = std::fs::remove_file(&path);
        let mut journal = Journal::open(&path)?;
        // Per project: working, not started, finished.
        for (project, numbers) in [("p", ["1", "2", "3"]), ("q", ["4", "5", "6"])] {
            let reg = register(1, project, ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
            journal.append(registration_event(&reg, owner())?)?;
            for number in numbers {
                journal.append(created_event(&session(number), project).into_event(0))?;
            }
            for (number, kind) in [(0, "session_init"), (2, "session_init"), (2, "session_result")] {
                let mut event = created_event(&session(numbers[number]), project);
                event.kind = kind.into();
                journal.append(event.into_event(0))?;
            }
        }
        // In p, on another device: waiting for a permission.
        let waiting = SessionRecord {
            device: "dev-b".into(),
            ..session("7")
        };
        journal.append(created_event(&waiting, "p").into_event(0))?;
        for kind in ["session_init", "permission_request"] {
            let mut event = created_event(&waiting, "p");
            event.kind = kind.into();
            journal.append(event.into_event(0))?;
        }
        let before = Registry::from_events(&read_all(&path)?.events);
        let state = before.get("7").and_then(|e| e.state);
        assert_eq!(state, Some(SessionState::WaitingPermission));
        let queued = [run(1, "p"), run(2, "q"), run(3, "p"), run(4, "q")];
        assert!(closing_events("p", &read_all(&path)?.events).is_empty());

        journal.append(archive_project("p", &read_all(&path)?.events, owner()).map_err(|e| format!("{e:?}"))?)?;
        let events = read_all(&path)?.events;
        assert!(!gives_out("p", &events));
        assert_eq!(runs_to_leave("p", &events, &queued), [RunId(1), RunId(3)]);
        assert!(gives_out("q", &events));
        assert!(runs_to_leave("q", &events, &queued).is_empty());
        assert!(closing_events("q", &events).is_empty());
        let closing = closing_events("p", &events);
        let shape: Vec<_> = closing
            .iter()
            .map(|e| (e.who.session.as_deref(), e.who.role, e.kind.as_str()))
            .collect();
        let want = [
            (Some("1"), Role::Program, "session_dropped"),
            (Some("2"), Role::Program, "session_start_rejected"),
            (Some("7"), Role::Program, "session_dropped"),
        ];
        assert_eq!(shape, want);
        let data: Vec<_> = closing.iter().map(|e| e.data.clone()).collect();
        let want = [("1", "dev-a"), ("2", "dev-a"), ("7", "dev-b")]
            .map(|(number, device)| json!({"reason": "project_archived", "session": number, "device": device}));
        assert_eq!(data, want);
        for event in closing {
            journal.append(event.into_event(0))?;
        }
        let events = read_all(&path)?.events;
        let sessions = Registry::from_events(&events);
        assert!(sessions.anomalies().is_empty());
        let states: Vec<_> = sessions.list().iter().map(|e| e.state).collect();
        use SessionState::{Dropped, Error, Finished, Working};
        let want = [
            Some(Dropped),
            Some(Error),
            Some(Finished),
            Some(Working),
            None,
            Some(Finished),
            Some(Dropped),
        ];
        assert_eq!(states, want);
        assert!(closing_events("p", &events).is_empty());

        journal.append(return_project("p", &events, owner(), &Default::default()).map_err(|e| format!("{e:?}"))?)?;
        let events = read_all(&path)?.events;
        for project in ["p", "q"] {
            assert!(gives_out(project, &events));
            assert!(runs_to_leave(project, &events, &queued).is_empty());
            assert!(closing_events(project, &events).is_empty());
        }
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
