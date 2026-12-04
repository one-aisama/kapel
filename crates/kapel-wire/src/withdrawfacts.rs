//! Reads what a withdrawal takes from the journal: the unit's open runs, queue place and branch (R-047).

use crate::withdraw::{WithdrawApplyError, apply_withdraw};
use kapel_core::core::Core;
use kapel_journal::{Recorded, State, state::STATUS_KIND};
use kapel_merge::queue::{Entry, Queue};
use kapel_metrics::kind;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{WithdrawFacts, WithdrawPlan};
use kapel_runs::list::{Run, RunList};
use kapel_runs::run::{ProjectId, Requirements, RunId, RunKind};
use serde_json::{Value, json};

/// The facts of the unit of the project as the journal holds them.
pub fn withdraw_facts(events: &[Recorded], project: &str, unit: &str) -> WithdrawFacts {
    let status = State::from_events(events).status_in(project, unit);
    let of_project = || events.iter().map(Recorded::event).filter(|e| e.project == project);
    let of_unit = || of_project().filter(|e| e.unit.as_deref() == Some(unit));
    let mut run_ids: Vec<String> = Vec::new();
    // A cancel may name no unit, so the whole project is read; it names the run in its data.
    for e in of_project() {
        match e.kind.as_str() {
            kind::RUN_QUEUED | kind::RUN_STARTED if e.unit.as_deref() == Some(unit) => {
                if let Some(run) = e.run.as_ref().filter(|run| !run_ids.contains(run)) {
                    run_ids.push(run.clone());
                }
            }
            kind::RUN_FINISHED => run_ids.retain(|run| e.run.as_ref() != Some(run)),
            "run_cancelled" => {
                if let Some(gone) = e.data.as_ref().and_then(|data| data.get("run")?.as_u64()) {
                    run_ids.retain(|run| *run != gone.to_string());
                }
            }
            _ => {}
        }
    }
    // The latest of the status moves and `queue_left` tells whether the unit left the queue since it entered.
    let latest = of_unit().rfind(|e| e.kind == STATUS_KIND || e.kind == "queue_left");
    let in_merge_queue = status == Some(UnitStatus::InMergeQueue) && latest.is_none_or(|e| e.kind != "queue_left");
    let listed = [json!(UnitStatus::InList), json!(UnitStatus::WaitsSlot)];
    let branch_open = of_unit()
        .filter(|e| e.kind == STATUS_KIND)
        .filter_map(|e| e.data.as_ref()?.get("status"))
        .any(|to: &Value| !listed.contains(to));
    WithdrawFacts {
        unit: unit.to_string(),
        status,
        run_ids,
        in_merge_queue,
        branch_open,
    }
}

/// Withdraws the unit with the facts of the journal, in one batch; see `apply_withdraw`.
pub fn withdraw_from_journal(
    core: &mut Core,
    project: &str,
    unit: &str,
    who: Role,
    reason: &str,
) -> Result<WithdrawPlan, WithdrawApplyError> {
    core.batch(|core| {
        let facts = withdraw_facts(core.events_after(0), project, unit);
        let mut list = RunList::default();
        // Only the ids matter to the withdrawal; a bad one is refused by `apply_withdraw`.
        for id in facts.run_ids.iter().filter_map(|run| run.parse().ok()) {
            list.enqueue(Run {
                id: RunId(id),
                project: ProjectId(project.to_string()),
                kind: RunKind::Short,
                requirements: Requirements::default(),
                enqueued_at: 0,
            });
        }
        let mut queue = Queue::new("");
        if facts.in_merge_queue {
            queue.entries.push(Entry {
                unit: facts.unit.clone(),
                change: String::new(),
            });
        }
        apply_withdraw(core, project, &mut list, &mut queue, &facts, who, reason)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runevents::{record_run_finished, record_run_queued, record_run_started};
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_model::RunOutcome;
    use kapel_plan::MoveProof;

    #[test]
    fn the_open_runs_queue_place_and_branch_are_taken_from_the_journal() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("withdrawfacts", "whole")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for (project, first) in [("web", 1), ("other", 11)] {
            for to in [
                UnitStatus::InList,
                UnitStatus::Running,
                UnitStatus::AtGate,
                UnitStatus::InMergeQueue,
            ] {
                record_move_in(&mut core, project, "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            record_run_queued(&mut core, project, RunId(first), "U-1")?;
            record_run_started(&mut core, project, RunId(first), "U-1", "a")?;
            record_run_finished(&mut core, project, RunId(first), "U-1", Some("a"), RunOutcome::Green)?;
            record_run_queued(&mut core, project, RunId(first + 1), "U-1")?;
            record_run_started(&mut core, project, RunId(first + 1), "U-1", "a")?;
            record_run_queued(&mut core, project, RunId(first + 2), "U-1")?;
        }
        let before = core.events_after(0).len();
        withdraw_from_journal(&mut core, "web", "U-1", Role::Center, "no need").map_err(|e| format!("{e:?}"))?;
        let added: Vec<_> = core.events_after(0)[before..].iter().map(Recorded::event).collect();
        let kinds: Vec<&str> = added.iter().map(|e| e.kind.as_str()).collect();
        let want = [
            "run_cancelled",
            "run_cancelled",
            "queue_left",
            "branch_closed",
            "unit_withdrawn",
            STATUS_KIND,
        ];
        assert_eq!(kinds, want);
        assert_eq!(added[0].data, Some(json!({"run": 2})));
        assert_eq!(added[1].data, Some(json!({"run": 3})));
        assert!(added.iter().all(|e| e.project == "web"));
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("web", "U-1"), Some(UnitStatus::Dropped));
        let other = withdraw_facts(core.events_after(0), "other", "U-1");
        assert_eq!(other.status, Some(UnitStatus::InMergeQueue));
        assert_eq!(other.run_ids, ["12", "13"]);
        assert!(other.in_merge_queue && other.branch_open);
        Ok(())
    }
}
