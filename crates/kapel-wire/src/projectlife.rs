//! A project's switch of system, archive and return, recorded in the journal (R-134, R-135, R-099).

use crate::base::draft;
use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_project::archive::{self, ArchiveError};
use kapel_project::archiveeffects::{closing_events, runs_to_leave};
use kapel_project::projectsystem::{self, SwitchError};
use kapel_runs::list::RunList;
use kapel_runs::run::RunId;
use kapel_system::store::SystemStore;
use serde_json::json;

/// Why a project's system was not switched, or the project not archived or returned.
#[derive(Debug, thiserror::Error)]
pub enum ProjectLifeError {
    #[error("the systems in the journal cannot be trusted: {0:?}")]
    History(JournalSystemsError),
    #[error("the switch of the system is refused: {0:?}")]
    Switch(SwitchError),
    #[error("the archive or the return is refused: {0:?}")]
    Archive(ArchiveError),
    #[error("{0}")]
    Core(#[from] CoreError),
}

/// The owner's live switch of the system the project is built by (R-135).
pub fn switch_project_system(core: &mut Core, project: &str, who: Who, system: &str) -> Result<(), ProjectLifeError> {
    record_checked(core, |events, store| {
        let made = projectsystem::switch_system(project, events, who, system, store);
        made.map_err(ProjectLifeError::Switch)
    })
}

/// What the live archive of a project stopped.
#[derive(Debug, PartialEq, Eq)]
pub struct Archived {
    pub closed_sessions: Vec<String>,
    pub left_runs: Vec<RunId>,
}

/// The owner's live archive of a project (R-134): records the archive, closes its open sessions
/// and takes its waiting runs out of the queue; started runs stay. The journal only records the
/// closing: the caller must stop the processes of `closed_sessions`.
/// All events are one batch, and the list changes only after it succeeded.
pub fn archive_project(
    core: &mut Core,
    list: &mut RunList,
    project: &str,
    who: Who,
) -> Result<Archived, ProjectLifeError> {
    let done = core.batch(|core| {
        let event = archive::archive_project(project, core.events_after(0), who);
        core.record(event.map_err(ProjectLifeError::Archive)?)?;
        let mut closed_sessions = Vec::new();
        for closing in closing_events(project, core.events_after(0)) {
            closed_sessions.extend(closing.who.session.clone());
            let seq = core.next_seq()?;
            core.append(closing.into_event(seq))?;
        }
        let left_runs = runs_to_leave(project, core.events_after(0), list.runs());
        for id in &left_runs {
            let mut event = draft("run_cancelled", Role::Program, None, json!({"run": id.0}));
            event.project = project.into();
            core.record(event)?;
        }
        Ok::<_, ProjectLifeError>(Archived {
            closed_sessions,
            left_runs,
        })
    })?;
    for &id in &done.left_runs {
        list.cancel(id);
    }
    Ok(done)
}

/// The owner's return of an archived project (R-134).
pub fn return_project(core: &mut Core, project: &str, who: Who) -> Result<(), ProjectLifeError> {
    record_checked(core, |events, store| {
        let made = archive::return_project(project, events, who, store);
        made.map_err(ProjectLifeError::Archive)
    })
}

/// Runs the call on the events and the systems replayed from them and records its event;
/// a refusal records nothing (R-099).
fn record_checked(
    core: &mut Core,
    call: impl FnOnce(&[Recorded], &SystemStore) -> Result<Event, ProjectLifeError>,
) -> Result<(), ProjectLifeError> {
    let events = core.events_after(0);
    let store = systems_from_journal(events).map_err(ProjectLifeError::History)?;
    let event = call(events, &store)?;
    core.record(event)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_runs::list::Run;
    use kapel_runs::run::{ProjectId, Requirements, RunKind};
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef, created_event};
    use kapel_system::record::Author;
    use kapel_system::system::System;

    fn who(role: Role) -> Who {
        Who {
            role,
            session: Some("s1".into()),
            env: None,
            model: None,
        }
    }

    #[test]
    fn a_switch_and_a_return_are_recorded_and_a_refusal_is_not() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("projectlife", "live")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let author = Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        let element = Element {
            id: "a".into(),
            kind: ElementKind::Guard,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: "x".into(),
        };
        let package = Package {
            version: Version(1),
            elements: vec![element],
            docs: vec![],
        };
        for name in ["web", "docs", "old"] {
            let system = System {
                name: name.into(),
                logic: "build in steps".into(),
                steps: vec![],
                rules: vec![],
                utilities: vec![],
                hooks: vec![],
                watchers: vec![],
                counters: vec![],
                plan_template: "template".into(),
                package: package.clone(),
            };
            create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        }
        let archive_system = |core: &mut Core, name: &str| -> Result<(), Box<dyn std::error::Error>> {
            let mut store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
            let draft = store.archive(name, &[], &author).map_err(|e| format!("{e:?}"))?;
            core.record(draft.into_event(0, "kapel"))?;
            Ok(())
        };
        archive_system(&mut core, "old")?;
        let reg = register(1, "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who(Role::Owner))?)?;
        let owner = || who(Role::Owner);
        let refused = |core: &mut Core, role, system: Option<&str>, expected: &str| {
            let before = std::fs::read(&path)?;
            let got = match system {
                Some(system) => switch_project_system(core, "p", who(role), system),
                None => return_project(core, "p", who(role)),
            };
            let got = format!("{got:?}");
            assert_eq!(got, format!("Err({expected})"));
            assert_eq!(std::fs::read(&path)?, before);
            Ok::<_, std::io::Error>(())
        };
        refused(&mut core, Role::Owner, Some("none"), "Switch(UnknownSystem)")?;
        refused(&mut core, Role::Owner, Some("old"), "Switch(ArchivedSystem)")?;
        refused(&mut core, Role::Center, Some("web"), "Switch(NotOwner)")?;
        refused(&mut core, Role::Owner, None, "Archive(NotArchived)")?;

        switch_project_system(&mut core, "p", owner(), "web")?;
        let last = core.events_after(0).last().ok_or("no event")?.event();
        assert_eq!(
            (last.kind.as_str(), last.project.as_str()),
            (projectsystem::SWITCHED, "p")
        );
        assert_eq!(last.who, owner());
        assert_eq!(last.data, Some(json!({"system": "web", "from": null})));

        let archived = archive::archive_project("p", core.events_after(0), owner()).map_err(|e| format!("{e:?}"))?;
        core.record(archived)?;
        archive_system(&mut core, "web")?;
        refused(&mut core, Role::Center, None, "Archive(NotOwner)")?;
        refused(&mut core, Role::Owner, None, "Archive(SystemArchived(\"web\"))")?;
        switch_project_system(&mut core, "p", owner(), "docs")?;
        return_project(&mut core, "p", owner())?;
        let reopened = Core::open(&path)?;
        assert!(!archive::archived("p", reopened.events_after(0)));
        let current = projectsystem::current_system("p", reopened.events_after(0));
        assert_eq!(current.as_deref(), Some("docs"));
        Ok(())
    }

    #[test]
    fn an_archive_closes_only_its_sessions_and_waiting_runs() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("projectlife", "archive")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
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
        let mut list = RunList::default();
        for (card, project, number, waiting, started) in [(1, "p", "s-p", 1, 2), (2, "q", "s-q", 3, 4)] {
            let reg = register(card, project, ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
            core.record(registration_event(&reg, who(Role::Owner))?)?;
            let session = SessionRecord {
                number: number.into(),
                device: "dev-a".into(),
                folder: "f".into(),
                role: Role::Executor,
                model: "m1".into(),
                effort: Effort::Low,
                permissions: Permissions::Default,
                system: SystemRef {
                    name: "sys".into(),
                    package_version: "1".into(),
                },
                variant: RoleVariant::Executor,
                resumes: None,
                started_by: None,
            };
            core.record(created_event(&session, project).into_event(0))?;
            for id in [waiting, started] {
                list.enqueue(Run {
                    id: RunId(id),
                    project: ProjectId(project.into()),
                    kind: RunKind::Short,
                    requirements: Requirements::default(),
                    enqueued_at: id,
                });
            }
            list.start(RunId(started), "dev-a").map_err(|e| format!("{e:?}"))?;
        }
        let before = core.events_after(0).len();

        let done = archive_project(&mut core, &mut list, "p", who(Role::Owner))?;
        assert_eq!(done.closed_sessions, ["s-p"]);
        assert_eq!(done.left_runs, [RunId(1)]);
        let added: Vec<_> = core.events_after(0)[before..]
            .iter()
            .map(|r| (r.event().kind.as_str(), r.event().project.as_str()))
            .collect();
        let want = [
            ("project_archived", "p"),
            ("session_start_rejected", "p"),
            ("run_cancelled", "p"),
        ];
        assert_eq!(added, want);
        assert_eq!(core.events_after(0)[before + 2].event().data, Some(json!({"run": 1})));
        let left: Vec<_> = list.runs().iter().map(|r| r.id).collect();
        assert_eq!(left, [RunId(3)]);

        let bytes = std::fs::read(&path)?;
        let again = archive_project(&mut core, &mut list, "p", who(Role::Owner));
        assert!(matches!(
            again,
            Err(ProjectLifeError::Archive(ArchiveError::AlreadyArchived))
        ));
        let center = archive_project(&mut core, &mut list, "q", who(Role::Center));
        assert!(matches!(center, Err(ProjectLifeError::Archive(ArchiveError::NotOwner))));
        assert_eq!(std::fs::read(&path)?, bytes);
        assert_eq!(list.runs().len(), 1);
        // A started run is still in the list: cancelling it finds it.
        assert!(list.cancel(RunId(2)) && list.cancel(RunId(4)));
        Ok(())
    }
}
