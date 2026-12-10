//! Restart recovery: drops the old sessions and finds the running units to give out again (R-010, R-099).

use std::collections::HashMap;

use kapel_core::core::{Core, CoreError};
use kapel_journal::state::STATUS_KIND;
use kapel_journal::{Event, Recorded, State, Who};
use kapel_metrics::kind;
use kapel_model::{Role, RunOutcome, UnitStatus};
use kapel_plan::PlanFile;
use kapel_runs::run::RunId;
use kapel_sessions::Registry;
use kapel_wire::active::{ActiveKind, active_now, record_active_ended};
use kapel_wire::linestart::open_run;
use kapel_wire::runevents::{record_full_run_finished, record_run_finished};
use serde_json::json;

use crate::reviewanswers;

const DROPPED: &str = "session_dropped";
const ORPHANED: &str = "unit_orphaned";

/// Called once at start, all-or-nothing: no session of the previous process is alive. A running unit with nobody on
/// it is orphaned, to be given out again (R-015); one whose last run is finished waits for the center; one handed in
/// keeps its run and, with no answer yet, waits for a new reviewer (R-057). A full run
/// left open is closed with no result (R-078).
pub fn recover(core: &mut Core, project: &str, plan: &PlanFile) -> Result<(), CoreError> {
    core.batch(|core| {
        let registry = Registry::from_events(core.events_after(0));
        for entry in registry.list() {
            if entry.project != project || entry.state.is_some_and(|s| s.is_terminal()) {
                continue;
            }
            let number = entry.record.number.as_str();
            // A session that never started stays without a state after a drop, so its event is looked up.
            let dropped = (core.events_after(0).iter().map(Recorded::event))
                .any(|e| e.kind == DROPPED && e.who.session.as_deref() == Some(number));
            if !dropped {
                let mut event = program_event(project, DROPPED, None);
                (event.who.role, event.who.session) = (entry.record.role, Some(number.to_string()));
                core.record(event)?;
            }
        }
        close_full_runs(core, project)?;
        orphan_units(core, project, plan)
    })
}

/// Closes with no result the runs of the project queued without a unit, the full runs, that have no finish.
fn close_full_runs(core: &mut Core, project: &str) -> Result<(), CoreError> {
    let before = core.events_after(0).to_vec();
    let open: Vec<RunId> = (before.iter().map(Recorded::event))
        .filter(|e| e.kind == kind::RUN_QUEUED && e.project == project && e.unit.is_none())
        .filter(|e| run_event(&before, project, kind::RUN_FINISHED, &e.run).is_none())
        .filter_map(|e| e.run.as_deref()?.parse().ok().map(RunId))
        .collect();
    for run in open {
        record_full_run_finished(core, project, run, RunOutcome::NoResult)?;
    }
    Ok(())
}

/// Closes the open runs and active lines of the running units with nobody on them and records them as orphaned.
fn orphan_units(core: &mut Core, project: &str, plan: &PlanFile) -> Result<(), CoreError> {
    let before = core.events_after(0).to_vec();
    let state = State::from_events(&before);
    let waiting = to_give_out(&before, project, plan);
    for unit in plan.units.iter().map(|u| u.id.as_str()) {
        if state.status_in(project, unit) != Some(UnitStatus::Running) {
            continue;
        }
        if let Some(commit) = handed_in(&before, project, unit) {
            // The reviewer died with the previous process: the build loop starts another for a waiting unit,
            // unless the review had already answered.
            if reviewanswers::read(&before, project, unit, &commit).0.is_none() {
                core.record(program_event(project, "review_waits_batch", Some(unit)))?;
            }
            continue;
        }
        let queued: Vec<&Event> = (before.iter().map(Recorded::event))
            .filter(|e| e.kind == kind::RUN_QUEUED && e.project == project && e.unit.as_deref() == Some(unit))
            .collect();
        let open: Vec<RunId> = (queued.iter())
            .filter(|e| e.project == project && run_event(&before, project, kind::RUN_FINISHED, &e.run).is_none())
            .filter_map(|e| e.run.as_deref()?.parse().ok().map(RunId))
            .collect();
        let never_queued = queued.is_empty() && !waiting.iter().any(|w| w == unit);
        if open.is_empty() && !never_queued {
            continue;
        }
        for run in open {
            let id = run.0.to_string();
            let started = run_event(&before, project, kind::RUN_STARTED, &Some(id.clone()));
            let device = started.and_then(|e| e.device.as_deref());
            record_run_finished(core, project, run, unit, device, RunOutcome::NoResult)?;
            if (active_now(&before).iter()).any(|a| a.kind == ActiveKind::Line && a.id == id) {
                record_active_ended(core, project, ActiveKind::Line, &id)?;
            }
        }
        core.record(program_event(project, ORPHANED, Some(unit)))?;
    }
    Ok(())
}

/// In plan order, the running units orphaned in the project with no run queued for them since.
pub fn to_give_out(events: &[Recorded], project: &str, plan: &PlanFile) -> Vec<String> {
    give_out(events.iter(), project, plan)
        .into_iter()
        .map(|(unit, _)| unit)
        .collect()
}

/// `to_give_out` over the project's events, with the seq of each unit's latest `unit_orphaned` event, in one pass.
pub fn give_out<'a>(
    events: impl IntoIterator<Item = &'a Recorded> + Clone,
    project: &str,
    plan: &PlanFile,
) -> Vec<(String, Option<u64>)> {
    // Per unit: the last status, whether the last of the orphaned and run-queued events is the orphaned one, its seq.
    let mut last: HashMap<&str, (Option<UnitStatus>, bool, Option<u64>)> = HashMap::new();
    for e in events.into_iter().map(Recorded::event).filter(|e| e.project == project) {
        let Some(unit) = e.unit.as_deref() else { continue };
        let slot = last.entry(unit).or_default();
        if e.kind == STATUS_KIND {
            let status = e.data.as_ref().and_then(|d| d.get("status")).cloned();
            slot.0 = status.and_then(|s| serde_json::from_value(s).ok()).or(slot.0);
        } else if e.kind == ORPHANED || e.kind == kind::RUN_QUEUED {
            slot.1 = e.kind == ORPHANED;
            slot.2 = if slot.1 { Some(e.seq) } else { slot.2 };
        }
    }
    let running = |u: &&(Option<UnitStatus>, bool, Option<u64>)| u.0 == Some(UnitStatus::Running) && u.1;
    (plan.units.iter())
        .filter_map(|u| Some((u.id.clone(), last.get(u.id.as_str())?)))
        .filter(|(_, slot)| running(slot))
        .map(|(unit, slot)| (unit, slot.2))
        .collect()
}

/// The commit handed in since the open run of the unit started: a later run of the unit reopens it.
pub(crate) fn handed_in(events: &[Recorded], project: &str, unit: &str) -> Option<String> {
    let (run, _) = open_run(events, project, unit)?;
    let started = run_event(events, project, kind::RUN_STARTED, &Some(run.0.to_string()))?;
    let own = (events.iter().rev().map(Recorded::event)).take_while(|e| e.seq > started.seq);
    let mut own = own.filter(|e| e.project == project && e.unit.as_deref() == Some(unit));
    let handed = own.find(|e| e.kind == "result_handed_in")?;
    Some(handed.data.as_ref()?.get("commit")?.as_str()?.to_owned())
}

/// The first event of this kind for the run of the project.
fn run_event<'a>(events: &'a [Recorded], project: &str, kind: &str, run: &Option<String>) -> Option<&'a Event> {
    (events.iter().map(Recorded::event)).find(|e| e.kind == kind && e.project == project && e.run == *run)
}

/// A program event with the restart as its reason; seq 0, `Core::record` sets it.
pub(crate) fn program_event(project: &str, kind: &str, unit: Option<&str>) -> Event {
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    Event {
        seq: 0,
        kind: kind.to_string(),
        project: project.to_string(),
        who,
        unit: unit.map(str::to_string),
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(json!({"reason": "the core restarted"})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_runs::run::RunKind;
    use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, SystemRef, created_event};
    use kapel_wire::active::record_active_started;
    use kapel_wire::runevents::{record_full_run_started, record_run_queued, record_run_started};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(std::path::PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn session(core: &mut Core, project: &str, number: &str, kinds: &[&str]) -> R {
        let new = NewSession {
            device: "d".into(),
            folder: "f".into(),
            role: Role::Executor,
            model: "m".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            started_by: None,
        };
        let system = SystemRef {
            name: "s".into(),
            package_version: "1".into(),
        };
        let record = SessionRecord::new(new, system, number.into())?;
        let created = created_event(&record, project).into_event(core.next_seq()?);
        core.append(created)?;
        for kind in kinds {
            let mut event = program_event(project, kind, None);
            event.who.session = Some(number.into());
            core.record(event)?;
        }
        Ok(())
    }

    #[test]
    fn a_restart_drops_each_open_session_of_the_project_once() -> R {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-recover-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let journal = dir.0.join("journal.jsonl");
        let mut core = Core::open(&journal)?;
        let plan = kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        session(&mut core, "p", "1", &["session_init"])?;
        session(&mut core, "p", "2", &[])?;
        session(&mut core, "p", "3", &["session_init", "session_result"])?;
        session(&mut core, "other", "4", &["session_init"])?;
        let start = core.events_after(0).len();
        recover(&mut core, "p", &plan)?;
        let added: Vec<_> = (core.events_after(0).iter().skip(start).map(Recorded::event))
            .map(|e| {
                (
                    e.kind.as_str(),
                    e.project.as_str(),
                    e.who.role,
                    e.who.session.as_deref(),
                )
            })
            .collect();
        let want = [
            (DROPPED, "p", Role::Executor, Some("1")),
            (DROPPED, "p", Role::Executor, Some("2")),
        ];
        assert_eq!(added, want);
        for recorded in core.events_after(0).iter().skip(start) {
            assert_eq!(recorded.event().data, Some(json!({"reason": "the core restarted"})));
        }
        drop(core);
        let mut core = Core::open(&journal)?;
        let reopened = core.events_after(0).len();
        recover(&mut core, "p", &plan)?;
        assert_eq!(core.events_after(0).len(), reopened);
        Ok(())
    }

    #[test]
    fn a_restart_gives_out_again_only_the_units_with_nobody_on_them() -> R {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-recover-units-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let journal = dir.0.join("journal.jsonl");
        let mut core = Core::open(&journal)?;
        let ids = ["U-1", "U-2", "U-3", "U-4", "U-5"];
        let units = ids.map(|id| format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n"));
        let plan = kapel_plan::parse_plan(&format!("wave = 1\n{}", units.concat())).map_err(|e| format!("{e:?}"))?;
        for unit in ids {
            let project = if unit == "U-5" { "other" } else { "p" };
            let mut event = program_event(project, "status", Some(unit));
            event.data = Some(json!({"status": "running"}));
            core.record(event)?;
        }
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "d")?;
        record_active_started(&mut core, "p", ActiveKind::Line, "1", Some("U-1"), "1")?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        record_run_queued(&mut core, "p", RunId(4), "U-4")?;
        record_run_finished(&mut core, "p", RunId(4), "U-4", None, RunOutcome::Green)?;
        record_run_queued(&mut core, "other", RunId(5), "U-5")?;
        let start = core.events_after(0).len();
        recover(&mut core, "p", &plan)?;
        let added: Vec<_> = (core.events_after(0).iter().skip(start).map(Recorded::event))
            .map(|e| {
                let run = e.run.as_deref();
                (e.kind.as_str(), e.unit.as_deref(), run, e.device.as_deref(), e.outcome)
            })
            .collect();
        let none = Some(RunOutcome::NoResult);
        let want = [
            (kind::RUN_FINISHED, Some("U-1"), Some("1"), Some("d"), none),
            ("active_ended", None, None, None, None),
            (ORPHANED, Some("U-1"), None, None, None),
            (kind::RUN_FINISHED, Some("U-2"), Some("2"), None, none),
            (ORPHANED, Some("U-2"), None, None, None),
            (ORPHANED, Some("U-3"), None, None, None),
        ];
        assert_eq!(added, want);
        let last = core.events_after(0).last().map(Recorded::event).ok_or("no event")?;
        assert_eq!((last.project.as_str(), last.who.role), ("p", Role::Program));
        assert_eq!(last.data, Some(json!({"reason": "the core restarted"})));
        assert!(active_now(core.events_after(0)).is_empty());
        let recovered = core.events_after(0).len();
        recover(&mut core, "p", &plan)?;
        assert_eq!(core.events_after(0).len(), recovered);
        drop(core);
        let mut core = Core::open(&journal)?;
        let reopened = core.events_after(0).len();
        recover(&mut core, "p", &plan)?;
        assert_eq!(core.events_after(0).len(), reopened);
        assert_eq!(to_give_out(core.events_after(0), "p", &plan), ["U-1", "U-2", "U-3"]);
        for (run, unit) in [(6, "U-1"), (7, "U-2"), (8, "U-3")] {
            record_run_queued(&mut core, "p", RunId(run), unit)?;
        }
        assert!(to_give_out(core.events_after(0), "p", &plan).is_empty());
        Ok(())
    }

    #[test]
    fn a_hand_in_of_an_earlier_run_leaves_the_unit_orphaned() -> R {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-recover-earlier-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let unit = "[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        let plan = kapel_plan::parse_plan(&format!("wave = 1\n{unit}")).map_err(|e| format!("{e:?}"))?;
        let mut status = program_event("p", "status", Some("U-1"));
        status.data = Some(json!({"status": "running"}));
        core.record(status)?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "d")?;
        let mut handed = program_event("p", "result_handed_in", Some("U-1"));
        handed.data = Some(json!({"unit": "U-1", "commit": "c1"}));
        core.record(handed)?;
        record_run_finished(&mut core, "p", RunId(1), "U-1", Some("d"), RunOutcome::Green)?;
        record_run_queued(&mut core, "p", RunId(2), "U-1")?;
        record_run_started(&mut core, "p", RunId(2), "U-1", "d")?;
        recover(&mut core, "p", &plan)?;
        assert_eq!(to_give_out(core.events_after(0), "p", &plan), ["U-1"]);
        Ok(())
    }

    #[test]
    fn a_restart_closes_the_open_full_run_of_the_project_once() -> R {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-recover-full-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let journal = dir.0.join("journal.jsonl");
        let mut core = Core::open(&journal)?;
        let plan = kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        record_full_run_started(&mut core, "p", RunId(1), 1, RunKind::Long)?;
        record_full_run_finished(&mut core, "p", RunId(1), RunOutcome::Green)?;
        record_full_run_started(&mut core, "p", RunId(2), 2, RunKind::Long)?;
        record_full_run_started(&mut core, "other", RunId(3), 1, RunKind::Long)?;
        let start = core.events_after(0).len();
        recover(&mut core, "p", &plan)?;
        let added: Vec<_> = (core.events_after(0).iter().skip(start).map(Recorded::event))
            .map(|e| {
                let (project, unit, run) = (e.project.as_str(), e.unit.as_deref(), e.run.as_deref());
                (e.kind.as_str(), project, unit, run, e.outcome)
            })
            .collect();
        let none = Some(RunOutcome::NoResult);
        assert_eq!(added, [(kind::RUN_FINISHED, "p", None, Some("2"), none)]);
        drop(core);
        let mut core = Core::open(&journal)?;
        let reopened = core.events_after(0).len();
        recover(&mut core, "p", &plan)?;
        assert_eq!(core.events_after(0).len(), reopened);
        Ok(())
    }

    #[test]
    fn a_unit_id_shared_by_two_projects_is_not_mixed() -> R {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-recover-shared-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let unit = "[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        let plan = kapel_plan::parse_plan(&format!("wave = 1\n{unit}")).map_err(|e| format!("{e:?}"))?;
        for (project, status) in [("p", "running"), ("other", "merged")] {
            let mut event = program_event(project, "status", Some("U-1"));
            event.data = Some(json!({"status": status}));
            core.record(event)?;
        }
        core.record(program_event("p", ORPHANED, Some("U-1")))?;
        assert_eq!(to_give_out(core.events_after(0), "p", &plan), ["U-1"]);
        assert!(to_give_out(core.events_after(0), "other", &plan).is_empty());
        Ok(())
    }
}
