//! Gate result and review verdict are recorded in the journal (R-050, R-055, R-057, R-099).

use crate::base::draft_in;
use crate::status::{MoveRecordError, record_move_in};
use kapel_core::core::{Core, CoreError};
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::review::Verdict;
use kapel_model::{Role, UnitStatus};
use kapel_plan::MoveProof;
use serde_json::json;

/// Records the gate result of a unit; `current` tells whether the mark still lets the tip pass.
pub fn record_gate_result(
    core: &mut Core,
    project: &str,
    unit: &str,
    mark: &GateMark,
    current: &Fingerprint,
) -> Result<(), CoreError> {
    let data = json!({
        "outcome": mark.outcome(),
        "failed_steps": mark.failed_steps(),
        "fingerprint": mark.fingerprint().as_str(),
        "current": mark.lets_pass(current),
    });
    core.record(draft_in(project, "gate_result", Role::Program, Some(unit), data))?;
    Ok(())
}

/// Records the verdict of a fresh reviewer; `current` is false once the tip has changed.
pub fn record_review(
    core: &mut Core,
    project: &str,
    unit: &str,
    verdict: &Verdict,
    tip: &Fingerprint,
) -> Result<(), CoreError> {
    let data = json!({
        "accepted": verdict.accepted(),
        "fingerprint": verdict.fingerprint().as_str(),
        "current": verdict.is_current(tip),
        "text": verdict.text(),
    });
    core.record(draft_in(project, "review_verdict", Role::Reviewer, Some(unit), data))?;
    Ok(())
}

/// Records gate result and verdict, then moves the unit from AtGate on: to the merge queue when both
/// let the tip pass, otherwise back to Running for rework (R-050, R-041, R-099).
pub fn settle_at_gate(
    core: &mut Core,
    project: &str,
    unit: &str,
    mark: &GateMark,
    verdict: &Verdict,
    tip: &Fingerprint,
) -> Result<UnitStatus, MoveRecordError> {
    record_gate_result(core, project, unit, mark, tip)?;
    record_review(core, project, unit, verdict, tip)?;
    let pass = mark.lets_pass(tip) && verdict.accepted() && verdict.is_current(tip);
    let to = if pass {
        UnitStatus::InMergeQueue
    } else {
        UnitStatus::Running
    };
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    record_move_in(core, project, unit, to, Role::Program, &proof)?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::{record_move_in, status_event_in};
    use crate::testdir::TestDir;
    use kapel_gate::review::ReviewerFacts;
    use kapel_gate::steps::{Gate, StepResult};
    use kapel_journal::State;
    use serde_json::Value;

    fn core(name: &str) -> Result<(TestDir, Core), CoreError> {
        let dir = TestDir::new("gateresult", name).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    fn mark(codes: &[i32], fp: &Fingerprint) -> GateMark {
        let steps = codes
            .iter()
            .enumerate()
            .map(|(i, c)| StepResult {
                name: format!("s{i}"),
                exit: Some(*c),
            })
            .collect();
        GateMark::from_gate(&Gate { steps }, fp.clone())
    }

    fn verdict(fp: &Fingerprint, accepted: bool) -> Result<Verdict, CoreError> {
        let facts = ReviewerFacts {
            reviewer_session: "r".into(),
            executor_session: "e".into(),
            reviewer_started_at: 2,
            commit_at: 1,
            history_items: 0,
        };
        Verdict::record(&facts, fp.clone(), accepted, "text").map_err(|_| CoreError::SeqExhausted)
    }

    fn last_data(core: &Core, kind: &str) -> Option<Value> {
        let mut all = core.events_after(0).iter().map(|r| r.event());
        all.rfind(|e| e.kind == kind)?.data.clone()
    }

    #[test]
    fn green_mark_is_current_and_stale_mark_is_not() -> Result<(), CoreError> {
        let (_dir, mut core) = core("green")?;
        let fp = Fingerprint::of("abc", "1");
        record_gate_result(&mut core, "demo", "U-1", &mark(&[0], &fp), &fp)?;
        let data = last_data(&core, "gate_result").ok_or(CoreError::SeqExhausted)?;
        assert_eq!((&data["outcome"], &data["current"]), (&json!("green"), &json!(true)));
        record_gate_result(&mut core, "demo", "U-1", &mark(&[0], &fp), &Fingerprint::of("abd", "1"))?;
        let data = last_data(&core, "gate_result").ok_or(CoreError::SeqExhausted)?;
        assert_eq!(data["current"], json!(false));
        Ok(())
    }

    #[test]
    fn red_mark_lists_failed_steps() -> Result<(), CoreError> {
        let (_dir, mut core) = core("red")?;
        let fp = Fingerprint::of("abc", "1");
        record_gate_result(&mut core, "demo", "U-1", &mark(&[0, 1], &fp), &fp)?;
        let data = last_data(&core, "gate_result").ok_or(CoreError::SeqExhausted)?;
        assert_eq!(
            (&data["failed_steps"], &data["current"]),
            (&json!(["s1"]), &json!(false))
        );
        Ok(())
    }

    #[test]
    fn accepted_and_rejected_verdicts_are_recorded() -> Result<(), CoreError> {
        let (_dir, mut core) = core("review")?;
        let fp = Fingerprint::of("abc", "1");
        record_review(&mut core, "demo", "U-1", &verdict(&fp, true)?, &fp)?;
        let data = last_data(&core, "review_verdict").ok_or(CoreError::SeqExhausted)?;
        assert_eq!((&data["accepted"], &data["current"]), (&json!(true), &json!(true)));
        record_review(
            &mut core,
            "demo",
            "U-1",
            &verdict(&fp, false)?,
            &Fingerprint::of("abd", "1"),
        )?;
        let data = last_data(&core, "review_verdict").ok_or(CoreError::SeqExhausted)?;
        assert_eq!((&data["accepted"], &data["text"]), (&json!(false), &json!("text")));
        assert_eq!(data["current"], json!(false));
        Ok(())
    }

    fn at_gate(core: &mut Core) -> Result<(), MoveRecordError> {
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [UnitStatus::InList, UnitStatus::Running, UnitStatus::AtGate] {
            record_move_in(core, "demo", "U-1", to, Role::Program, &proof)?;
        }
        Ok(())
    }

    #[test]
    fn green_mark_and_accepted_verdict_give_the_merge_queue() -> Result<(), MoveRecordError> {
        let (_dir, mut core) = core("settle-ok")?;
        at_gate(&mut core)?;
        let fp = Fingerprint::of("abc", "1");
        let to = settle_at_gate(&mut core, "demo", "U-1", &mark(&[0], &fp), &verdict(&fp, true)?, &fp)?;
        assert_eq!(to, UnitStatus::InMergeQueue);
        let kinds: Vec<String> = core.events_after(0).iter().map(|r| r.event().kind.clone()).collect();
        assert_eq!(kinds[kinds.len() - 3..], ["gate_result", "review_verdict", "status"]);
        let settled = core.events_after(0).iter().rev().take(3);
        let projects: Vec<&str> = settled.map(|r| r.event().project.as_str()).collect();
        assert_eq!(projects, ["demo"; 3]);
        Ok(())
    }

    #[test]
    fn two_projects_sharing_a_unit_id_keep_their_statuses_apart() -> Result<(), MoveRecordError> {
        let (_dir, mut core) = core("two-projects")?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        at_gate(&mut core)?;
        let first = status_event_in("other", "U-1", None, UnitStatus::InList, Role::Program, &proof)?;
        core.record(first)?;
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("demo", "U-1"), Some(UnitStatus::AtGate));
        assert_eq!(state.status_in("other", "U-1"), Some(UnitStatus::InList));
        Ok(())
    }

    #[test]
    fn red_mark_gives_rework() -> Result<(), MoveRecordError> {
        let (_dir, mut core) = core("settle-red")?;
        at_gate(&mut core)?;
        let fp = Fingerprint::of("abc", "1");
        let to = settle_at_gate(&mut core, "demo", "U-1", &mark(&[1], &fp), &verdict(&fp, true)?, &fp)?;
        assert_eq!(to, UnitStatus::Running);
        Ok(())
    }

    #[test]
    fn verdict_for_an_old_tip_gives_rework() -> Result<(), MoveRecordError> {
        let (_dir, mut core) = core("settle-old")?;
        at_gate(&mut core)?;
        let (old, tip) = (Fingerprint::of("abc", "1"), Fingerprint::of("abd", "1"));
        let to = settle_at_gate(&mut core, "demo", "U-1", &mark(&[0], &tip), &verdict(&old, true)?, &tip)?;
        assert_eq!(to, UnitStatus::Running);
        Ok(())
    }
}
