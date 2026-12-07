//! The owner's withdrawal of a unit: runs cancelled, queue left, branch closed, open sessions stopped (R-047, R-021).

use crate::backend::registered;
use crate::live::Live;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::{Recorded, State};
use kapel_link::Done;
use kapel_model::{Role, UnitStatus};
use kapel_plan::PlanFile;
use kapel_sessions::Registry;
use kapel_wire::plan::plan_change_event;
use kapel_wire::status::MoveRecordError;
use kapel_wire::withdraw::WithdrawApplyError;
use kapel_wire::withdrawfacts::withdraw_from_journal;
use serde_json::json;

fn refused(why: String) -> Refusal {
    Refusal::Refused(why)
}

/// Withdraws the unit of the project by the owner's action, with the reason; `plan` is the effective plan of the
/// project (with the cuts applied). A refusal records nothing.
pub fn withdraw(core: &mut Core, plan: &PlanFile, project: &str, unit: &str, why: &str) -> Result<Done, Refusal> {
    if why.trim().is_empty() {
        return Err(refused("a reason is needed".to_string()));
    }
    let events = core.events_after(0);
    if !registered(events, project) {
        return Err(refused(format!("no project {project}")));
    }
    let planned = plan.units.iter().find(|u| u.id == unit);
    let planned = planned.ok_or_else(|| refused(format!("no unit {unit} in the plan")))?;
    let status = State::from_events(events).status_in(project, unit);
    if let Some(over @ (UnitStatus::Merged | UnitStatus::Done | UnitStatus::Dropped)) = status {
        return Err(refused(format!("unit {unit} is {}", over.label())));
    }
    let parent = std::slice::from_ref(&planned.item);
    let seq = core.batch(|core| {
        withdraw_from_journal(core, project, unit, Role::Owner, why)?;
        let mut change = plan_change_event(project, "removed", unit, parent, Role::Owner);
        if let Some(data) = &mut change.data {
            data["why"] = json!(why);
            data["affects"] = json!(kapel_plan::affects(plan, unit));
        }
        Ok(core.record(change)?.event().seq)
    });
    let seq = seq.map_err(|e| match e {
        WithdrawApplyError::Plan(_) | WithdrawApplyError::Move(MoveRecordError::Move(_)) => refused(e.to_string()),
        _ => Refusal::Unavailable(e.to_string()),
    })?;
    Ok(Done { seq: Some(seq) })
}

/// Stops the sessions of the withdrawn unit that are still open.
pub fn close_open_sessions(live: &mut impl Live, events: &[Recorded], project: &str, unit: &str) {
    let all = events.iter().map(Recorded::event);
    let of_unit: Vec<_> = all
        .filter(|e| e.kind == "session_created" && e.project == project && e.unit.as_deref() == Some(unit))
        .filter_map(|e| e.data.as_ref()?.get("number")?.as_str())
        .collect();
    let registry = Registry::from_events(events);
    let open = registry.list().into_iter().filter(|entry| {
        let number = entry.record.number.as_str();
        entry.project == project && of_unit.contains(&number) && !entry.state.is_some_and(|s| s.is_terminal())
    });
    let numbers: Vec<_> = open.map(|entry| entry.record.number.clone()).collect();
    live.close_sessions(&numbers);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use kapel_core::pages::Pages;
    use kapel_journal::Recorded;
    use kapel_journal::state::STATUS_KIND;
    use kapel_link::Action;
    use kapel_plan::{MoveProof, PlanFile, parse_plan};
    use kapel_runs::run::RunId;
    use kapel_wire::runevents::{record_run_queued, record_run_started};
    use kapel_wire::status::record_move_in;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    /// Gives its plan and keeps the units that left the queue and the sessions to close.
    struct Spy(Option<PlanFile>, Vec<String>, Vec<String>);

    impl Live for Spy {
        fn plan(&mut self, _project: &str) -> Option<PlanFile> {
            self.0.clone()
        }
        fn left_queue(&mut self, project: &str, units: &[String]) {
            self.1.extend(units.iter().map(|unit| format!("{project}/{unit}")));
        }
        fn close_sessions(&mut self, numbers: &[String]) {
            self.2.extend_from_slice(numbers);
        }
    }

    #[test]
    fn a_queued_running_unit_is_withdrawn_and_refusals_record_nothing() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-withdrawunit-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let registration = json!({"seq": 0, "kind": "project_registered", "project": "p", "unit": null,
            "who": {"role": "program", "session": null}, "data": data});
        core.record(serde_json::from_value(registration)?)?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        use UnitStatus::{AtGate, InList, InMergeQueue, Merged, Running};
        for (unit, last) in [("U-1", None), ("U-2", Some(Merged))] {
            for to in [InList, Running, AtGate, InMergeQueue].into_iter().chain(last) {
                record_move_in(&mut core, "p", unit, to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
        }
        for (number, unit) in [("1", "U-1"), ("2", "U-2")] {
            let data = json!({
                "number": number, "device": "d", "folder": "f", "role": "executor", "model": "m",
                "effort": "low", "permissions": "plan", "variant": "executor",
                "system": {"name": "web", "package_version": "1"}, "resumes": null,
            });
            let who = json!({"role": "program", "session": number});
            let created = json!({"seq": 0, "kind": "session_created", "project": "p", "unit": unit,
                "who": who, "data": data});
            core.record(serde_json::from_value(created)?)?;
        }
        for run in [1, 2] {
            record_run_queued(&mut core, "p", RunId(run), "U-1")?;
            record_run_started(&mut core, "p", RunId(run), "U-1", "d")?;
        }
        let unit = |id| format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
        let plan = parse_plan(&format!("wave=1\n{}{}{}", unit("U-1"), unit("U-2"), unit("U-3")))
            .map_err(|e| format!("{e:?}"))?;
        let mut backend = Backend::new(Spy(None, Vec::new(), Vec::new()));
        let action = |project: &str, unit: &str, why: &str| Action::WithdrawUnit {
            project: project.into(),
            unit: unit.into(),
            reason: why.into(),
        };
        let before = core.events_after(0).len();
        let answer = backend.act(&mut core, &action("p", "U-1", "no need"));
        assert!(matches!(answer, Err(Refusal::Unavailable(_))), "{answer:?}");
        backend.live.0 = Some(plan);
        for (project, unit, why) in [
            ("p", "U-2", "no need"),
            ("p", "U-1", " "),
            ("p", "U-9", "no need"),
            ("q", "U-1", "no need"),
        ] {
            let answer = backend.act(&mut core, &action(project, unit, why));
            assert!(matches!(answer, Err(Refusal::Refused(_))), "{answer:?}");
        }
        let unlisted = backend.act(&mut core, &action("p", "U-3", "no need"));
        let words = "a unit with no status cannot become dropped";
        assert!(
            matches!(&unlisted, Err(Refusal::Refused(why)) if why == words),
            "{unlisted:?}"
        );
        assert_eq!(core.events_after(0).len(), before);
        assert!(backend.live.1.is_empty() && backend.live.2.is_empty());
        let done = backend.act(&mut core, &action("p", "U-1", "no need"));
        let done = done.map_err(|e| format!("{e:?}"))?;
        let added: Vec<_> = core.events_after(0)[before..].iter().map(Recorded::event).collect();
        let kinds: Vec<_> = added.iter().map(|e| e.kind.as_str()).collect();
        let want = [
            "run_cancelled",
            "run_cancelled",
            "queue_left",
            "branch_closed",
            "unit_withdrawn",
            STATUS_KIND,
            "plan_change",
        ];
        assert_eq!(kinds, want);
        let last = added.last().ok_or("no event")?;
        assert_eq!((last.who.role, Some(last.seq)), (Role::Owner, done.seq));
        let data = last.data.as_ref().ok_or("no data")?;
        assert_eq!(
            (&data["change"], &data["why"], &data["affects"]),
            (&json!("removed"), &json!("no need"), &json!(["P"]))
        );
        let status = State::from_events(core.events_after(0)).status_in("p", "U-1");
        assert_eq!(status, Some(UnitStatus::Dropped));
        let again = backend.act(&mut core, &action("p", "U-1", "no need"));
        assert!(matches!(again, Err(Refusal::Refused(_))), "{again:?}");
        assert_eq!(core.events_after(0).len(), before + want.len());
        assert_eq!(backend.live.1, ["p/U-1"]);
        assert_eq!(backend.live.2, ["1"]);
        Ok(())
    }
}
