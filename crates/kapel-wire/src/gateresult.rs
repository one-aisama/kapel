//! Gate result and review verdict are recorded in the journal (R-050, R-055, R-057, R-099).

use crate::base::draft;
use kapel_core::core::{Core, CoreError};
use kapel_gate::mark::{Fingerprint, GateMark};
use kapel_gate::review::Verdict;
use kapel_model::Role;
use serde_json::json;

/// Records the gate result of a unit; `current` tells whether the mark still lets the tip pass.
pub fn record_gate_result(
    core: &mut Core,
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
    core.record(draft("gate_result", Role::Program, Some(unit), data))?;
    Ok(())
}

/// Records the verdict of a fresh reviewer; `current` is false once the tip has changed.
pub fn record_review(core: &mut Core, unit: &str, verdict: &Verdict, tip: &Fingerprint) -> Result<(), CoreError> {
    let data = json!({
        "accepted": verdict.accepted(),
        "fingerprint": verdict.fingerprint().as_str(),
        "current": verdict.is_current(tip),
        "text": verdict.text(),
    });
    core.record(draft("review_verdict", Role::Reviewer, Some(unit), data))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_gate::review::ReviewerFacts;
    use kapel_gate::steps::{Gate, StepResult};
    use serde_json::Value;

    fn core(name: &str) -> Result<Core, CoreError> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-gateresult-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let core = Core::open(&dir.join("journal.jsonl"));
        let _ = std::fs::remove_dir_all(dir);
        core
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
        let all = core.events_after(0).iter().map(|r| r.event());
        all.filter(|e| e.kind == kind).next_back()?.data.clone()
    }

    #[test]
    fn green_mark_is_current_and_stale_mark_is_not() -> Result<(), CoreError> {
        let mut core = core("green")?;
        let fp = Fingerprint::of("abc", "1");
        record_gate_result(&mut core, "U-1", &mark(&[0], &fp), &fp)?;
        let data = last_data(&core, "gate_result").ok_or(CoreError::SeqExhausted)?;
        assert_eq!((&data["outcome"], &data["current"]), (&json!("green"), &json!(true)));
        record_gate_result(&mut core, "U-1", &mark(&[0], &fp), &Fingerprint::of("abd", "1"))?;
        let data = last_data(&core, "gate_result").ok_or(CoreError::SeqExhausted)?;
        assert_eq!(data["current"], json!(false));
        Ok(())
    }

    #[test]
    fn red_mark_lists_failed_steps() -> Result<(), CoreError> {
        let mut core = core("red")?;
        let fp = Fingerprint::of("abc", "1");
        record_gate_result(&mut core, "U-1", &mark(&[0, 1], &fp), &fp)?;
        let data = last_data(&core, "gate_result").ok_or(CoreError::SeqExhausted)?;
        assert_eq!(
            (&data["failed_steps"], &data["current"]),
            (&json!(["s1"]), &json!(false))
        );
        Ok(())
    }

    #[test]
    fn accepted_and_rejected_verdicts_are_recorded() -> Result<(), CoreError> {
        let mut core = core("review")?;
        let fp = Fingerprint::of("abc", "1");
        record_review(&mut core, "U-1", &verdict(&fp, true)?, &fp)?;
        let data = last_data(&core, "review_verdict").ok_or(CoreError::SeqExhausted)?;
        assert_eq!((&data["accepted"], &data["current"]), (&json!(true), &json!(true)));
        record_review(&mut core, "U-1", &verdict(&fp, false)?, &Fingerprint::of("abd", "1"))?;
        let data = last_data(&core, "review_verdict").ok_or(CoreError::SeqExhausted)?;
        assert_eq!((&data["accepted"], &data["text"]), (&json!(false), &json!("text")));
        assert_eq!(data["current"], json!(false));
        Ok(())
    }
}
