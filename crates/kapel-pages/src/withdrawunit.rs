//! The owner's withdrawal of a unit: runs cancelled, queue left, branch closed, plan change recorded (R-047, R-021).

use crate::backend::registered;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::State;
use kapel_link::Done;
use kapel_model::{Role, UnitStatus};
use kapel_plan::PlanFile;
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
        WithdrawApplyError::Plan(_) | WithdrawApplyError::Move(MoveRecordError::Move(_)) => refused(format!("{e:?}")),
        _ => Refusal::Unavailable(format!("{e:?}")),
    })?;
    Ok(Done { seq: Some(seq) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::live::Live;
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

    /// Gives its plan and keeps the units that left the queue.
    struct Spy(Option<PlanFile>, Vec<String>);

    impl Live for Spy {
        fn plan(&mut self, _project: &str) -> Option<PlanFile> {
            self.0.clone()
        }
        fn left_queue(&mut self, units: &[String]) {
            self.1.extend_from_slice(units);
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
        for run in [1, 2] {
            record_run_queued(&mut core, "p", RunId(run), "U-1")?;
            record_run_started(&mut core, "p", RunId(run), "U-1", "d")?;
        }
        let unit = |id| format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
        let plan = parse_plan(&format!("wave=1\n{}{}", unit("U-1"), unit("U-2"))).map_err(|e| format!("{e:?}"))?;
        let mut backend = Backend::new(Spy(None, Vec::new()));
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
        assert_eq!(core.events_after(0).len(), before);
        assert!(backend.live.1.is_empty());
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
        assert_eq!(backend.live.1, ["U-1"]);
        Ok(())
    }
}
