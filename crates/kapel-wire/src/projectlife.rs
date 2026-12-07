//! A project's switch of system, archive and return, recorded in the journal (R-134, R-135, R-099).

use crate::active::{ActiveKind, record_active_ended};
use crate::base::draft_in;
use crate::linestart::open_run;
use crate::runevents::record_run_finished;
use crate::status::{MoveRecordError, record_move_in};
use crate::systemword::{JournalSystemsError, systems_from_journal};
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded, State, Who};
use kapel_metrics::kind;
use kapel_model::{Role, RunOutcome, UnitStatus};
use kapel_plan::MoveProof;
use kapel_project::archive::{self, ArchiveError};
use kapel_project::archiveeffects::{closing_events, runs_to_leave};
use kapel_project::projectsystem::{self, SwitchError};
use kapel_runs::list::RunList;
use kapel_runs::run::RunId;
use kapel_system::store::SystemStore;
use serde_json::json;
use std::collections::BTreeSet;

/// Why a project's system was not switched, or the project not archived or returned.
#[derive(Debug, thiserror::Error)]
pub enum ProjectLifeError {
    #[error("the systems in the journal cannot be trusted: {0}")]
    History(JournalSystemsError),
    #[error("the switch of the system is refused: {0}")]
    Switch(SwitchError),
    #[error("the archive or the return is refused: {}", archive_words(.0))]
    Archive(ArchiveError),
    #[error("{0}")]
    Core(#[from] CoreError),
    #[error("a status move was not recorded: {0}")]
    Move(MoveRecordError),
}

impl From<MoveRecordError> for ProjectLifeError {
    fn from(e: MoveRecordError) -> Self {
        Self::Move(e)
    }
}

/// The refused archive or return in plain words.
fn archive_words(error: &ArchiveError) -> String {
    match error {
        ArchiveError::NotRegistered => "the project is not registered".to_string(),
        ArchiveError::NotOwner => "only the owner may do this".to_string(),
        ArchiveError::AlreadyArchived => "the project is already archived".to_string(),
        ArchiveError::NotArchived => "the project is not archived".to_string(),
        ArchiveError::SystemArchived(name) => {
            format!("its system {name} is archived, switch the project to another one first")
        }
    }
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
    /// The units that left the merge queue unmerged.
    pub left_queue: Vec<String>,
}

/// The owner's live archive of a project (R-134): records the archive, closes its open sessions,
/// takes its waiting runs out of the queue and ends the lines whose executor was still working;
/// a run with a handed-in result stays. A unit in the merge queue leaves it unmerged and is running again,
/// so after a return it enters through the gate again; the caller must drop `left_queue` from its queue. The journal only records the closing: the caller must stop
/// the processes of `closed_sessions`.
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
            core.record(draft_in(
                project,
                "run_cancelled",
                Role::Program,
                None,
                json!({"run": id.0}),
            ))?;
        }
        end_working_lines(core, project)?;
        let mut left_queue = Vec::new();
        let state = State::from_events(core.events_after(0));
        for unit in project_units(core.events_after(0), project) {
            if state.status_in(project, &unit) == Some(UnitStatus::InMergeQueue) {
                leave_merge_queue(core, project, &unit)?;
                left_queue.push(unit);
            }
        }
        Ok::<_, ProjectLifeError>(Archived {
            closed_sessions,
            left_runs,
            left_queue,
        })
    })?;
    for &id in &done.left_runs {
        list.cancel(id);
    }
    Ok(done)
}

/// Takes the unit out of the merge queue unmerged: records `queue_left` and makes the unit running, so that
/// it goes through a new run and the gate again (R-134). The caller batches the two writes (R-099).
pub(crate) fn leave_merge_queue(core: &mut Core, project: &str, unit: &str) -> Result<(), ProjectLifeError> {
    core.record(draft_in(project, "queue_left", Role::Program, Some(unit), json!({})))?;
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    record_move_in(core, project, unit, UnitStatus::Running, Role::Program, &proof)?;
    Ok(())
}

/// The units of the project, named by its run events: status events do not carry the real project.
fn project_units(events: &[Recorded], project: &str) -> BTreeSet<String> {
    let events = events.iter().map(Recorded::event);
    let queued = events.filter(|e| e.kind == kind::RUN_QUEUED && e.project == project);
    queued.filter_map(|e| e.unit.clone()).collect()
}

/// Ends the open run and the line of each unit of the project that has no result handed in since the run
/// started: the run has no result and the unit stays running, so that it can be reworked after a return (R-091, R-016).
fn end_working_lines(core: &mut Core, project: &str) -> Result<(), ProjectLifeError> {
    for unit in project_units(core.events_after(0), project) {
        let events = core.events_after(0);
        let Some((run, device)) = open_run(events, project, &unit) else {
            continue;
        };
        let id = run.0.to_string();
        let mut since_start = events.iter().map(Recorded::event).skip_while(|e| {
            !(e.kind == kind::RUN_STARTED && e.project == project && e.run.as_deref() == Some(id.as_str()))
        });
        // No start in this project: the open run is another project's unit of the same name.
        if since_start.next().is_none() {
            continue;
        }
        let of_unit = |e: &Event| {
            let named = e.unit.as_deref() == Some(unit.as_str());
            named && e.project == project && e.kind == "result_handed_in"
        };
        if since_start.any(of_unit) {
            continue;
        }
        let waits = State::from_events(events).status_in(project, &unit) == Some(UnitStatus::WaitsAnswer);
        record_run_finished(core, project, run, &unit, Some(&device), RunOutcome::NoResult)?;
        record_active_ended(core, project, ActiveKind::Line, &id)?;
        if waits {
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            record_move_in(core, project, &unit, UnitStatus::Running, Role::Program, &proof)?;
        }
    }
    Ok(())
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
    use crate::active::active_now;
    use crate::buildloop::tests::{PLAN, StandIn};
    use crate::buildloop::{Signal, StepOutcome, step};
    use crate::gated::end_run;
    use crate::giveout::GiveOutInputs;
    use crate::linestart::start_line;
    use crate::pick::LoopContext;
    use crate::status::{record_move_in, status_event_in};
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_metrics::settings::Settings;
    use kapel_plan::MoveError;
    use kapel_plan::{UsageReading, parse_plan};
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_runs::list::Run;
    use kapel_runs::run::{ProjectId, Requirements, RunKind};
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef, created_event};
    use kapel_system::record::Author;
    use kapel_system::replay::{Fault, ReplayError};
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
    fn every_refusal_is_told_in_plain_words() {
        let archive = |e| ProjectLifeError::Archive(e).to_string();
        let told = "the archive or the return is refused:";
        for (error, words) in [
            (ArchiveError::NotRegistered, "the project is not registered"),
            (ArchiveError::NotOwner, "only the owner may do this"),
            (ArchiveError::AlreadyArchived, "the project is already archived"),
            (ArchiveError::NotArchived, "the project is not archived"),
            (
                ArchiveError::SystemArchived("web".into()),
                "its system web is archived, switch the project to another one first",
            ),
        ] {
            assert_eq!(archive(error), format!("{told} {words}"));
        }
        assert_eq!(
            ProjectLifeError::Switch(SwitchError::ArchivedSystem).to_string(),
            "the switch of the system is refused: the system is archived"
        );
        let error = ReplayError {
            seq: 7,
            fault: Fault::Version,
        };
        let words = error.to_string();
        assert_eq!(
            ProjectLifeError::History(JournalSystemsError::Replay(error)).to_string(),
            format!("the systems in the journal cannot be trusted: {words}")
        );
        let illegal = MoveError::IllegalMove {
            from: None,
            to: UnitStatus::Done,
        };
        assert_eq!(
            ProjectLifeError::Move(MoveRecordError::Move(illegal)).to_string(),
            "a status move was not recorded: a unit with no status cannot become done"
        );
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
                connection: None,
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

    #[test]
    fn after_a_return_only_the_working_executors_lines_are_over() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("projectlife", "lines")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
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
        let reg = register(1, "demo", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who(Role::Owner))?)?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let settings = Settings::default();
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &settings,
            running_subcenters: &[],
            now_ms: 0,
        };
        let reading = || UsageReading { percent: 10 };
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        // U-1 hands its result in; U-2 is working; U-3 waits for an answer.
        let project = "demo";
        for unit in ["U-1", "U-2", "U-3"] {
            for to in [UnitStatus::InList, UnitStatus::Running] {
                record_move_in(&mut core, project, unit, to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            start_line(&mut core, "demo", &mut StandIn(None), unit).map_err(|e| format!("{e:?}"))?;
            if unit == "U-1" {
                let signal = Signal::HandedIn {
                    session: "S-1".into(),
                    unit: unit.into(),
                    commit: "c1".into(),
                };
                step(&mut core, &ctx, &mut StandIn(None), reading(), signal).map_err(|e| format!("{e:?}"))?;
            }
        }
        record_move_in(&mut core, "demo", "U-3", UnitStatus::WaitsAnswer, Role::Program, &proof)
            .map_err(|e| format!("{e:?}"))?;

        archive_project(&mut core, &mut RunList::default(), "demo", who(Role::Owner))?;
        return_project(&mut core, "demo", who(Role::Owner))?;

        let events = core.events_after(0);
        assert!(open_run(events, "demo", "U-1").is_some());
        let lines: Vec<_> = active_now(events).into_iter().map(|a| a.unit).collect();
        assert_eq!(lines, [Some("U-1".to_string())]);
        let finished = events
            .iter()
            .map(Recorded::event)
            .filter(|e| e.kind == kind::RUN_FINISHED);
        let finished: Vec<_> = finished
            .map(|e| (e.unit.as_deref(), e.project.as_str(), e.outcome))
            .collect();
        let ended = |unit| (Some(unit), "demo", Some(RunOutcome::NoResult));
        assert_eq!(finished, [ended("U-2"), ended("U-3")]);
        let state = State::from_events(events);
        for unit in ["U-1", "U-2", "U-3"] {
            assert_eq!(state.status_in("demo", unit), Some(UnitStatus::Running), "{unit}");
        }
        for unit in ["U-2", "U-3"] {
            let signal = Signal::Rework { unit: unit.into() };
            let done = step(&mut core, &ctx, &mut StandIn(None), reading(), signal).map_err(|e| format!("{e:?}"))?;
            assert!(matches!(done.as_slice(), [StepOutcome::Started { .. }]), "{done:?}");
        }
        Ok(())
    }

    #[test]
    fn an_archive_takes_only_its_units_out_of_the_merge_queue() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("projectlife", "mergequeue")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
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
        let reg = register(1, "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who(Role::Owner))?)?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for (project, unit) in [("p", "U-1"), ("q", "U-2")] {
            for to in [UnitStatus::InList, UnitStatus::Running] {
                record_move_in(&mut core, project, unit, to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            start_line(&mut core, project, &mut StandIn(None), unit).map_err(|e| format!("{e:?}"))?;
            end_run(&mut core, project, unit, RunOutcome::Green, UnitStatus::AtGate).map_err(|e| format!("{e:?}"))?;
            record_move_in(
                &mut core,
                project,
                unit,
                UnitStatus::InMergeQueue,
                Role::Program,
                &proof,
            )
            .map_err(|e| format!("{e:?}"))?;
        }
        let before = core.events_after(0).len();

        let done = archive_project(&mut core, &mut RunList::default(), "p", who(Role::Owner))?;

        assert_eq!(done.left_queue, ["U-1"]);
        let events = core.events_after(0);
        let left = events[before..].iter().map(Recorded::event);
        let left: Vec<_> = left
            .filter(|e| e.kind == "queue_left")
            .map(|e| (e.project.as_str(), e.unit.as_deref()))
            .collect();
        assert_eq!(left, [("p", Some("U-1"))]);
        assert!(open_run(events, "p", "U-1").is_none());
        let state = State::from_events(events);
        assert_eq!(state.status_in("p", "U-1"), Some(UnitStatus::Running));
        assert_eq!(state.status_in("q", "U-2"), Some(UnitStatus::InMergeQueue));
        Ok(())
    }

    #[test]
    fn an_archive_does_not_mix_projects_that_share_a_unit_id() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("projectlife", "sharedid")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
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
        let reg = register(1, "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who(Role::Owner))?)?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running] {
            record_move_in(&mut core, "p", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        start_line(&mut core, "p", &mut StandIn(None), "U-1").map_err(|e| format!("{e:?}"))?;
        end_run(&mut core, "p", "U-1", RunOutcome::Green, UnitStatus::AtGate).map_err(|e| format!("{e:?}"))?;
        // The same id in q, written last and in the queue while p's unit is at the gate.
        let mut current = None;
        for to in [
            UnitStatus::InList,
            UnitStatus::Running,
            UnitStatus::AtGate,
            UnitStatus::InMergeQueue,
        ] {
            core.record(
                status_event_in("q", "U-1", current, to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?,
            )?;
            current = Some(to);
        }

        let done = archive_project(&mut core, &mut RunList::default(), "p", who(Role::Owner))?;

        assert!(done.left_queue.is_empty());
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("p", "U-1"), Some(UnitStatus::AtGate));
        assert_eq!(state.status_in("q", "U-1"), Some(UnitStatus::InMergeQueue));
        Ok(())
    }
}
