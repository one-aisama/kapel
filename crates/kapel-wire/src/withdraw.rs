//! Applies a withdraw plan: cancels the runs and takes the unit out of the merge queue (R-047, R-099).

use crate::base::draft;
use kapel_core::core::{Core, CoreError};
use kapel_merge::queue::Queue;
use kapel_model::Role;
use kapel_plan::WithdrawPlan;
use kapel_runs::list::RunList;
use kapel_runs::run::RunId;
use serde_json::json;

/// Why a withdraw plan could not be applied.
#[derive(Debug)]
pub enum WithdrawApplyError {
    /// A run id that is not the text of a u64.
    BadRunId(String),
    Core(CoreError),
}

impl From<CoreError> for WithdrawApplyError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

/// Cancels each run of the plan (one `run_cancelled` event each) and, when planned, removes the unit from the queue (`queue_left`).
pub fn apply_withdraw_effects(
    core: &mut Core,
    list: &mut RunList,
    queue: &mut Queue,
    plan: &WithdrawPlan,
) -> Result<(), WithdrawApplyError> {
    let ids = plan
        .cancel_runs
        .iter()
        .map(|s| s.parse::<u64>().map_err(|_| WithdrawApplyError::BadRunId(s.clone())))
        .collect::<Result<Vec<_>, _>>()?;
    for id in ids {
        list.cancel(RunId(id));
        core.record(draft(
            "run_cancelled",
            Role::Program,
            Some(&plan.unit),
            json!({"run": id}),
        ))?;
    }
    if plan.leave_queue {
        queue.entries.retain(|e| e.unit != plan.unit);
        core.record(draft("queue_left", Role::Program, Some(&plan.unit), json!({})))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_merge::queue::Entry;
    use kapel_model::UnitStatus;
    use kapel_runs::list::Run;
    use kapel_runs::run::{ProjectId, Requirements, RunKind};

    type R = Result<(), WithdrawApplyError>;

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

    /// Removes the temp folder when the test ends, also when it fails.
    struct TempDir(std::path::PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup(name: &str) -> Result<(TempDir, Core, RunList, Queue), WithdrawApplyError> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-withdraw-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let dir = TempDir(dir);
        let core = Core::open(&dir.0.join("journal.jsonl"))?;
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
        apply_withdraw_effects(&mut core, &mut list, &mut queue, &plan(&["1", "3"], false))?;
        let left: Vec<u64> = list.runs().iter().map(|r| r.id.0).collect();
        assert_eq!(left, vec![2]);
        assert_eq!(kinds(&core), vec!["run_cancelled", "run_cancelled"]);
        assert_eq!(core.events_after(1)[1].event().data, Some(json!({"run": 3})));
        Ok(())
    }

    #[test]
    fn queue_entry_leaves_and_the_others_keep_order() -> R {
        let (_dir, mut core, mut list, mut queue) = setup("queue")?;
        apply_withdraw_effects(&mut core, &mut list, &mut queue, &plan(&[], true))?;
        assert_eq!(queued(&queue), vec!["U-1", "U-3"]);
        assert_eq!(kinds(&core), vec!["queue_left"]);
        assert_eq!(core.events_after(1)[0].event().unit.as_deref(), Some("U-2"));
        Ok(())
    }

    #[test]
    fn leave_queue_false_does_not_touch_the_queue() -> R {
        let (_dir, mut core, mut list, mut queue) = setup("keep")?;
        apply_withdraw_effects(&mut core, &mut list, &mut queue, &plan(&[], false))?;
        assert_eq!(queued(&queue), vec!["U-1", "U-2", "U-3"]);
        assert!(kinds(&core).is_empty());
        Ok(())
    }

    #[test]
    fn a_bad_run_id_changes_nothing() -> R {
        let (_dir, mut core, mut list, mut queue) = setup("bad")?;
        let r = apply_withdraw_effects(&mut core, &mut list, &mut queue, &plan(&["1", "x"], true));
        assert!(matches!(r, Err(WithdrawApplyError::BadRunId(s)) if s == "x"));
        assert_eq!(list.runs().len(), 3);
        assert_eq!(queue.entries.len(), 3);
        assert!(kinds(&core).is_empty());
        Ok(())
    }
}
