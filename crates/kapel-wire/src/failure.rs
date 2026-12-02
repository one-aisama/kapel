//! Wiring of failure records to the journal.

use kapel_core::core::{Core, CoreError};
use kapel_core::failures::{guard_crashed, stuck_analysis};
use kapel_gate::counter::CounterAction;
use kapel_journal::Recorded;

/// Records the stuck analysis event of a stuck counter action; other actions record nothing (R-099, R-119).
pub fn record_counter_action(
    core: &mut Core,
    project: &str,
    unit: &str,
    action: CounterAction,
) -> Result<Option<Recorded>, CoreError> {
    let CounterAction::Stuck {
        reason,
        analysis_required: true,
    } = action
    else {
        return Ok(None);
    };
    let cause_seq = core
        .events_after(0)
        .iter()
        .rev()
        .map(Recorded::event)
        .find(|e| e.kind == "merge_failed" && e.project == project && e.unit.as_deref() == Some(unit))
        .map(|e| e.seq);
    let event = stuck_analysis(project, unit, &format!("{reason:?}"), cause_seq);
    core.record(event).map(|r| Some(r.clone()))
}

/// Records that a guard process crashed, with its exit code when it had one (R-117).
pub fn record_guard_crash(
    core: &mut Core,
    project: &str,
    guard: &str,
    exit: Option<i32>,
) -> Result<Recorded, CoreError> {
    let mut event = guard_crashed(guard, exit);
    event.project = project.to_string();
    core.record(event).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::record_failure;
    use crate::testdir::TestDir;
    use kapel_gate::counter::StuckReason;
    use kapel_merge::queue::{Check, Entry, Queue};
    use serde_json::json;

    /// A core whose journal holds one merge_failed event of U-1.
    fn core_with_failure(name: &str) -> Result<(TestDir, Core), CoreError> {
        let dir = TestDir::new("failure", name).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let mut q = Queue::new("m0");
        let entry = Entry {
            unit: "U-1".into(),
            change: "c1".into(),
        };
        q.push(entry).map_err(|_| CoreError::SeqExhausted)?;
        let check = Check {
            base: "m0".into(),
            stack: vec!["c1".into()],
        };
        record_failure(
            &mut core,
            "web",
            &q.fail(&check, "c1").map_err(|_| CoreError::SeqExhausted)?,
        )?;
        Ok((dir, core))
    }

    fn stuck(reason: StuckReason) -> CounterAction {
        CounterAction::Stuck {
            reason,
            analysis_required: true,
        }
    }

    #[test]
    fn each_stuck_reason_records_one_analysis_with_its_cause() -> Result<(), CoreError> {
        for (reason, name) in [
            (StuckReason::TwoCutsFailed, "TwoCutsFailed"),
            (StuckReason::NoMovement, "NoMovement"),
        ] {
            let (_dir, mut core) = core_with_failure(name)?;
            let rec = record_counter_action(&mut core, "web", "U-1", stuck(reason))?.ok_or(CoreError::SeqExhausted)?;
            let analyses = core
                .events_after(0)
                .iter()
                .filter(|r| r.event().kind == "stuck_analysis");
            assert_eq!(analyses.count(), 1);
            assert_eq!(rec.event().data, Some(json!({"analysis": name})));
            assert_eq!(rec.event().project, "web");
        }
        Ok(())
    }

    #[test]
    fn continue_and_cut_finer_record_nothing() -> Result<(), CoreError> {
        let (_dir, mut core) = core_with_failure("quiet")?;
        let before = core.events_after(0).len();
        for action in [CounterAction::Continue, CounterAction::CutFiner] {
            assert!(record_counter_action(&mut core, "web", "U-1", action)?.is_none());
        }
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn the_analysis_points_at_the_merge_failed_event() -> Result<(), CoreError> {
        let (_dir, mut core) = core_with_failure("cause")?;
        let failed_seq = core.events_after(0).last().map(|r| r.event().seq);
        let rec = record_counter_action(&mut core, "web", "U-1", stuck(StuckReason::NoMovement))?;
        let event = rec.ok_or(CoreError::SeqExhausted)?.event().clone();
        assert_eq!(event.unit.as_deref(), Some("U-1"));
        assert_eq!(event.cause, failed_seq);
        assert!(failed_seq.is_some());
        Ok(())
    }

    #[test]
    fn the_cause_is_looked_up_in_the_same_project() -> Result<(), CoreError> {
        let (_dir, mut core) = core_with_failure("other-project")?;
        let rec = record_counter_action(&mut core, "api", "U-1", stuck(StuckReason::NoMovement))?;
        assert_eq!(rec.ok_or(CoreError::SeqExhausted)?.event().cause, None);
        Ok(())
    }

    #[test]
    fn a_guard_crash_is_recorded_with_the_exit_code() -> Result<(), CoreError> {
        let (_dir, mut core) = core_with_failure("crash")?;
        let rec = record_guard_crash(&mut core, "web", "g1", Some(3))?;
        assert_eq!(rec.event().kind, "guard_crashed");
        assert_eq!(rec.event().data, Some(json!({"guard": "g1", "exit": 3})));
        assert_eq!(rec.event().project, "web");
        Ok(())
    }
}
