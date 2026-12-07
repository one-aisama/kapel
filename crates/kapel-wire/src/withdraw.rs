//! Withdraws a unit: cancels its runs, leaves the merge queue, records the branch close and the move to Dropped (R-047, R-044, R-099).

use crate::base::draft_in;
use crate::status::{MoveRecordError, move_words, record_move_in, status_event_in};
use kapel_core::core::{Core, CoreError};
use kapel_journal::State;
use kapel_merge::queue::Queue;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, WithdrawError, WithdrawFacts, WithdrawPlan, plan_withdraw};
use kapel_runs::list::RunList;
use kapel_runs::run::RunId;
use serde_json::json;
use std::fmt;

/// Why a withdraw plan could not be applied.
#[derive(Debug)]
pub enum WithdrawApplyError {
    /// A run id that is not the text of a u64.
    BadRunId(String),
    Core(CoreError),
    /// The withdrawal was refused by the plan rules.
    Plan(WithdrawError),
    /// The move to Dropped was refused or not recorded.
    Move(MoveRecordError),
}

impl fmt::Display for WithdrawApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadRunId(id) => write!(f, "the run number {id} is not a number"),
            Self::Core(e) => e.fmt(f),
            Self::Plan(WithdrawError::ReasonRequired) => f.write_str("a reason is needed"),
            Self::Plan(WithdrawError::Move(e)) => f.write_str(&move_words(*e)),
            Self::Move(e) => e.fmt(f),
        }
    }
}

impl From<CoreError> for WithdrawApplyError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

impl From<WithdrawError> for WithdrawApplyError {
    fn from(e: WithdrawError) -> Self {
        Self::Plan(e)
    }
}

impl From<MoveRecordError> for WithdrawApplyError {
    fn from(e: MoveRecordError) -> Self {
        Self::Move(e)
    }
}

/// Withdraws the unit of the given project (every event carries it); a refusal comes before anything is changed or recorded.
/// Journal first: the run list and the queue change only after every write succeeded; when one fails,
/// they stay as before. The journal is append-only, so events written before the failing one stay.
/// The status move is last, so the journal does not show the unit as Dropped.
/// `branch_closed` only records the decision: closing the git branch is the caller's job.
pub fn apply_withdraw(
    core: &mut Core,
    project: &str,
    list: &mut RunList,
    queue: &mut Queue,
    facts: &WithdrawFacts,
    who: Role,
    reason: &str,
) -> Result<WithdrawPlan, WithdrawApplyError> {
    let plan = plan_withdraw(facts, who, reason)?;
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    // The plan trusts the facts; the journal's status must allow the move too.
    let current = State::from_events(core.events_after(0)).status_in(project, &plan.unit);
    status_event_in(project, &plan.unit, current, UnitStatus::Dropped, who, &proof).map_err(MoveRecordError::from)?;
    let ids = record_effects(core, project, &plan)?;
    let unit = Some(plan.unit.as_str());
    if plan.close_branch {
        core.record(draft_in(project, "branch_closed", Role::Program, unit, json!({})))?;
    }
    let data = json!({"record": plan.record});
    core.record(draft_in(project, "unit_withdrawn", who, unit, data))?;
    record_move_in(core, project, &plan.unit, UnitStatus::Dropped, who, &proof)?;
    change_effects(list, queue, &plan, &ids);
    Ok(plan)
}

/// Cancels each run of the plan (one `run_cancelled` event each) and, when planned, removes the unit from the queue (`queue_left`).
/// All events are written first; the list and the queue change only after every write succeeded.
/// The journal is append-only, so events written before a failing one stay.
pub fn apply_withdraw_effects(
    core: &mut Core,
    project: &str,
    list: &mut RunList,
    queue: &mut Queue,
    plan: &WithdrawPlan,
) -> Result<(), WithdrawApplyError> {
    let ids = record_effects(core, project, plan)?;
    change_effects(list, queue, plan, &ids);
    Ok(())
}

/// Parses every run id (a bad one is refused before anything is recorded), then writes the events.
fn record_effects(core: &mut Core, project: &str, plan: &WithdrawPlan) -> Result<Vec<RunId>, WithdrawApplyError> {
    let ids = plan
        .cancel_runs
        .iter()
        .map(|s| {
            s.parse()
                .map(RunId)
                .map_err(|_| WithdrawApplyError::BadRunId(s.clone()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    for id in &ids {
        core.record(draft_in(
            project,
            "run_cancelled",
            Role::Program,
            Some(&plan.unit),
            json!({"run": id.0}),
        ))?;
    }
    if plan.leave_queue {
        let unit = Some(plan.unit.as_str());
        core.record(draft_in(project, "queue_left", Role::Program, unit, json!({})))?;
    }
    Ok(ids)
}

/// Changes the run list and the queue; call only after every event is written.
fn change_effects(list: &mut RunList, queue: &mut Queue, plan: &WithdrawPlan, ids: &[RunId]) {
    for &id in ids {
        list.cancel(id);
    }
    if plan.leave_queue {
        queue.entries.retain(|e| e.unit != plan.unit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_merge::queue::Entry;
    use kapel_plan::MoveError;
    use kapel_runs::list::Run;
    use kapel_runs::run::{ProjectId, Requirements, RunKind};

    type R = Result<(), WithdrawApplyError>;

    const P: &str = "alpha";

    fn plan(runs: &[&str], leave_queue: bool) -> WithdrawPlan {
        WithdrawPlan {
            unit: "U-2".into(),
            cancel_runs: runs.iter().map(|s| (*s).into()).collect(),
            leave_queue,
            close_branch: false,
            new_status: UnitStatus::Dropped,
            record: String::new(),
        }
    }

    fn setup(name: &str) -> Result<(TestDir, Core, RunList, Queue), WithdrawApplyError> {
        let dir = TestDir::new("withdraw", name).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        let mut list = RunList::default();
        for id in 1..=3 {
            list.enqueue(Run {
                id: RunId(id),
                project: ProjectId("p".into()),
                kind: RunKind::Short,
                requirements: Requirements::default(),
                enqueued_at: id,
            });
        }
        let mut queue = Queue::new("m0");
        for i in 1..=3 {
            let entry = Entry {
                unit: format!("U-{i}"),
                change: format!("c{i}"),
            };
            queue.push(entry).map_err(|_| CoreError::SeqExhausted)?;
        }
        Ok((dir, core, list, queue))
    }

    fn kinds(core: &Core) -> Vec<String> {
        core.events_after(1).iter().map(|r| r.event().kind.clone()).collect()
    }

    fn queued(q: &Queue) -> Vec<&str> {
        q.entries.iter().map(|e| e.unit.as_str()).collect()
    }

    #[test]
    fn runs_are_cancelled_with_one_event_each() -> R {
        let (_dir, mut core, mut list, mut queue) = setup("runs")?;
        apply_withdraw_effects(&mut core, P, &mut list, &mut queue, &plan(&["1", "3"], false))?;
        let left: Vec<u64> = list.runs().iter().map(|r| r.id.0).collect();
        assert_eq!(left, vec![2]);
        assert_eq!(kinds(&core), vec!["run_cancelled", "run_cancelled"]);
        assert_eq!(core.events_after(1)[1].event().data, Some(json!({"run": 3})));
        Ok(())
    }

    #[test]
    fn queue_entry_leaves_and_the_others_keep_order() -> R {
        let (_dir, mut core, mut list, mut queue) = setup("queue")?;
        apply_withdraw_effects(&mut core, P, &mut list, &mut queue, &plan(&[], true))?;
        assert_eq!(queued(&queue), vec!["U-1", "U-3"]);
        assert_eq!(kinds(&core), vec!["queue_left"]);
        assert_eq!(core.events_after(1)[0].event().unit.as_deref(), Some("U-2"));
        Ok(())
    }

    #[test]
    fn leave_queue_false_does_not_touch_the_queue() -> R {
        let (_dir, mut core, mut list, mut queue) = setup("keep")?;
        apply_withdraw_effects(&mut core, P, &mut list, &mut queue, &plan(&[], false))?;
        assert_eq!(queued(&queue), vec!["U-1", "U-2", "U-3"]);
        assert!(kinds(&core).is_empty());
        Ok(())
    }

    #[test]
    fn a_bad_run_id_changes_nothing() -> R {
        let (_dir, mut core, mut list, mut queue) = setup("bad")?;
        let r = apply_withdraw_effects(&mut core, P, &mut list, &mut queue, &plan(&["1", "x"], true));
        assert!(matches!(r, Err(WithdrawApplyError::BadRunId(s)) if s == "x"));
        assert_eq!(list.runs().len(), 3);
        assert_eq!(queue.entries.len(), 3);
        assert!(kinds(&core).is_empty());
        Ok(())
    }

    fn move_to(core: &mut Core, path: &[UnitStatus]) -> R {
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for &to in path {
            record_move_in(core, P, "U-2", to, Role::Center, &proof)?;
        }
        Ok(())
    }

    const TO_GATE: [UnitStatus; 3] = [UnitStatus::InList, UnitStatus::Running, UnitStatus::AtGate];

    fn facts(status: UnitStatus) -> WithdrawFacts {
        WithdrawFacts {
            unit: "U-2".into(),
            status: Some(status),
            run_ids: vec!["2".into()],
            in_merge_queue: true,
            branch_open: true,
        }
    }

    #[test]
    fn a_unit_at_gate_ends_dropped_with_every_step_in_the_journal() -> R {
        let (_dir, mut core, mut list, mut queue) = setup("whole")?;
        move_to(&mut core, &TO_GATE)?;
        let before = kinds(&core).len();
        let at_gate = facts(UnitStatus::AtGate);
        let done = apply_withdraw(&mut core, P, &mut list, &mut queue, &at_gate, Role::Center, "late")?;
        let left: Vec<u64> = list.runs().iter().map(|r| r.id.0).collect();
        assert_eq!(left, vec![1, 3]);
        assert_eq!(queued(&queue), vec!["U-1", "U-3"]);
        assert_eq!(
            kinds(&core)[before..],
            [
                "run_cancelled",
                "queue_left",
                "branch_closed",
                "unit_withdrawn",
                kapel_journal::state::STATUS_KIND,
            ]
        );
        let events = core.events_after(1);
        let added = &events[before..];
        assert!(added.iter().all(|r| r.event().unit.as_deref() == Some("U-2")));
        assert!(added.iter().all(|r| r.event().project == P));
        assert_eq!(added[3].event().data, Some(json!({"record": done.record})));
        assert_eq!(added[3].event().who.role, Role::Center);
        assert_eq!(added[4].event().who.role, Role::Center);
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in(P, "U-2"), Some(UnitStatus::Dropped));
        Ok(())
    }

    #[test]
    fn a_unit_id_shared_with_another_project_is_not_mixed() -> R {
        let (_dir, mut core, mut list, mut queue) = setup("shared")?;
        move_to(&mut core, &TO_GATE)?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let first = status_event_in("beta", "U-2", None, UnitStatus::InList, Role::Center, &proof)
            .map_err(MoveRecordError::from)?;
        core.record(first)?;
        let drop = status_event_in(
            "beta",
            "U-2",
            Some(UnitStatus::InList),
            UnitStatus::Dropped,
            Role::Center,
            &proof,
        )
        .map_err(MoveRecordError::from)?;
        core.record(drop)?;
        let at_gate = facts(UnitStatus::AtGate);
        apply_withdraw(&mut core, P, &mut list, &mut queue, &at_gate, Role::Center, "late")?;
        assert!(kinds(&core).contains(&"unit_withdrawn".to_string()));
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in(P, "U-2"), Some(UnitStatus::Dropped));
        assert_eq!(state.status_in("beta", "U-2"), Some(UnitStatus::Dropped));
        Ok(())
    }

    /// Lets exactly `n` further records succeed; the next one finds no free seq.
    fn fail_after(core: &mut Core, n: u64) -> R {
        let mut filler = draft_in(P, "filler", Role::Program, None, json!({}));
        filler.seq = u64::MAX - n;
        core.append(filler)?;
        Ok(())
    }

    #[test]
    fn a_failed_write_leaves_list_and_queue_unchanged() -> R {
        for n in 0..=5 {
            let (_dir, mut core, mut list, mut queue) = setup(&format!("fail{n}"))?;
            move_to(&mut core, &TO_GATE)?;
            fail_after(&mut core, n)?;
            let at_gate = facts(UnitStatus::AtGate);
            let r = apply_withdraw(&mut core, P, &mut list, &mut queue, &at_gate, Role::Center, "late");
            let state = State::from_events(core.events_after(0));
            let (ok, left, status) = match n {
                5 => (true, 2, UnitStatus::Dropped),
                _ => (false, 3, UnitStatus::AtGate),
            };
            assert_eq!(r.is_ok(), ok, "n = {n}");
            assert_eq!(list.runs().len(), left, "n = {n}");
            assert_eq!(queue.entries.len(), left, "n = {n}");
            assert_eq!(state.status_in(P, "U-2"), Some(status), "n = {n}");
        }
        Ok(())
    }

    #[test]
    fn effects_failing_on_the_second_write_change_nothing() -> R {
        let (_dir, mut core, mut list, mut queue) = setup("second")?;
        fail_after(&mut core, 1)?;
        let r = apply_withdraw_effects(&mut core, P, &mut list, &mut queue, &plan(&["1", "3"], true));
        assert!(matches!(r, Err(WithdrawApplyError::Core(CoreError::SeqExhausted))));
        assert_eq!(list.runs().len(), 3);
        assert_eq!(queued(&queue), vec!["U-1", "U-2", "U-3"]);
        Ok(())
    }

    /// Runs a withdrawal that must be refused and checks that nothing changed.
    fn refused(name: &str, path: &[UnitStatus], seen: UnitStatus, who: Role, reason: &str) -> R {
        let (_dir, mut core, mut list, mut queue) = setup(name)?;
        move_to(&mut core, path)?;
        let before = kinds(&core);
        let r = apply_withdraw(&mut core, P, &mut list, &mut queue, &facts(seen), who, reason);
        assert_eq!(kinds(&core), before);
        assert_eq!(list.runs().len(), 3);
        assert_eq!(queue.entries.len(), 3);
        r.map(|_| ())
    }

    #[test]
    fn a_dropped_unit_is_refused_and_nothing_is_recorded() {
        let path = [UnitStatus::InList, UnitStatus::Dropped];
        let r = refused("dropped", &path, UnitStatus::Dropped, Role::Center, "again");
        assert!(matches!(
            r,
            Err(WithdrawApplyError::Plan(WithdrawError::Move(
                MoveError::IllegalMove { .. }
            )))
        ));
    }

    #[test]
    fn a_blank_reason_is_refused_and_nothing_is_recorded() {
        let r = refused("blank", &TO_GATE, UnitStatus::AtGate, Role::Center, "  ");
        assert!(matches!(
            r,
            Err(WithdrawApplyError::Plan(WithdrawError::ReasonRequired))
        ));
    }

    #[test]
    fn the_program_may_not_withdraw() {
        let r = refused("program", &TO_GATE, UnitStatus::AtGate, Role::Program, "late");
        assert!(matches!(
            r,
            Err(WithdrawApplyError::Plan(WithdrawError::Move(
                MoveError::RoleNotAllowed { .. }
            )))
        ));
    }

    #[test]
    fn stale_facts_are_refused_by_the_journal_status() {
        let path = [UnitStatus::InList, UnitStatus::Dropped];
        let r = refused("stale", &path, UnitStatus::AtGate, Role::Center, "late");
        assert!(matches!(
            r,
            Err(WithdrawApplyError::Move(MoveRecordError::Move(
                MoveError::IllegalMove { .. }
            )))
        ));
    }
}
