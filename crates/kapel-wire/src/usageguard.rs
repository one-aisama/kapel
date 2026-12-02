//! Wiring of the usage threshold decision to give-out and the journal (R-039).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::KAPEL_WIDE;
use kapel_metrics::settings::Settings;
use kapel_model::Role;
use kapel_plan::{GiveOutFacts, PlanFile, Refusal, StopPlan, UsageDecision, UsageReading};
use serde_json::json;

/// Decides on the reading; on Stop records `usage_stop` and `waiting_notice`, on Proceed records nothing (R-039).
pub fn check_usage(
    core: &mut Core,
    reading: UsageReading,
    settings: &Settings,
    running_subcenters: &[String],
) -> Result<StopPlan, CoreError> {
    let stop_percent = settings.get("usage_stop_percent").unwrap_or(99);
    let decision = kapel_plan::decide(reading, u32::try_from(stop_percent).unwrap_or(u32::MAX));
    let plan = kapel_plan::stop_plan(decision, running_subcenters);
    if decision == UsageDecision::Stop {
        let data = json!({"percent": reading.percent, "stop_percent": stop_percent, "stop": plan.stop});
        core.record(draft_in(KAPEL_WIDE, "usage_stop", Role::Program, None, data))?;
        let notice = json!({"text": plan.notice});
        core.record(draft_in(KAPEL_WIDE, "waiting_notice", Role::Program, None, notice))?;
    }
    Ok(plan)
}

/// The give-out check with the stop plan applied first.
pub fn give_out(plan: &PlanFile, unit_id: &str, facts: &GiveOutFacts, stop: &StopPlan) -> Result<(), Vec<Refusal>> {
    kapel_plan::give_out_check_with_usage(plan, unit_id, facts, stop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn open(name: &str) -> Result<(TestDir, Core), CoreError> {
        let dir = TestDir::new("usageguard", name).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    fn reading(percent: u32) -> UsageReading {
        UsageReading { percent }
    }

    #[test]
    fn below_threshold_records_nothing() -> Result<(), CoreError> {
        let (_dir, mut core) = open("below")?;
        let base = core.events_after(0).len();
        let plan = check_usage(&mut core, reading(98), &Settings::default(), &["s1".into()])?;
        assert!(!plan.refuse_give_out);
        assert!(core.events_after(0).iter().all(|r| r.event().kind != "usage_stop"));
        assert_eq!(core.events_after(0).len(), base);
        Ok(())
    }

    #[test]
    fn at_threshold_records_both_events_and_refuses() -> Result<(), CoreError> {
        let (_dir, mut core) = open("at")?;
        let base = core.events_after(0).len();
        let plan = check_usage(
            &mut core,
            reading(99),
            &Settings::default(),
            &["s1".into(), "s2".into()],
        )?;
        assert!(plan.refuse_give_out);
        assert_eq!(plan.stop, vec!["s1".to_string(), "s2".to_string()]);
        let kinds: Vec<&str> = core
            .events_after(0)
            .iter()
            .skip(base)
            .map(|r| r.event().kind.as_str())
            .collect();
        assert_eq!(kinds, ["usage_stop", "waiting_notice"]);
        let mut written = core.events_after(0).iter().skip(base);
        assert!(written.all(|r| r.event().project == KAPEL_WIDE));
        Ok(())
    }

    #[test]
    fn changed_setting_moves_threshold() -> Result<(), CoreError> {
        let (_dir, mut core) = open("moved")?;
        let base = core.events_after(0).len();
        let mut settings = Settings::default();
        assert_eq!(settings.change("usage_stop_percent", 90, "center", "safer", 1), Ok(()));
        let plan = check_usage(&mut core, reading(95), &settings, &[])?;
        assert!(plan.refuse_give_out);
        assert_eq!(core.events_after(0).len(), base + 2);
        Ok(())
    }
}
