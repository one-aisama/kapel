//! The counter of the project's wave review loop, rebuilt from the journal (R-048).

use kapel_gate::counter::{CounterAction, CounterSettings, UnitCounter};
use kapel_journal::Recorded;
use kapel_model::RunOutcome;

/// Rebuilds the counter of the review loop: each `wave_review_gave_up` of the project is one red attempt whose failed
/// step set is its reason text. The center's cuts of a review have no journal record that names the review, so the
/// cuts stay 0 here and the counter counts its own cuts from the decisions it returns.
pub fn review_counter(events: &[Recorded], project: &str, settings: &CounterSettings) -> (UnitCounter, CounterAction) {
    let mut counter = UnitCounter::default();
    let mut action = CounterAction::Continue;
    let own = events.iter().map(Recorded::event);
    for event in own.filter(|e| e.project == project && e.kind == "wave_review_gave_up") {
        let reason = event.data.as_ref().and_then(|d| d["reason"].as_str());
        let steps = [reason.unwrap_or_default().to_string()];
        action = counter.record(settings, "wave_review", RunOutcome::Red, &steps);
    }
    (counter, action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_gate::counter::StuckReason;
    use kapel_model::Role;
    use serde_json::json;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// The action after the project `p` gave up the reviews with the given reasons, and one of project `q`.
    fn after(name: &str, reasons: &[&str]) -> R<(UnitCounter, CounterAction)> {
        let dir = TestDir::new("reviewcounter", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let other = draft_in("q", "wave_review_gave_up", Role::Program, None, json!({"reason": "x"}));
        core.record(other)?;
        for reason in reasons {
            let data = json!({"wave": 1, "reason": reason});
            core.record(draft_in("p", "wave_review_gave_up", Role::Program, None, data))?;
        }
        Ok(review_counter(core.events_after(0), "p", &CounterSettings::default()))
    }

    #[test]
    fn the_threshold_of_give_ups_cuts_finer_and_other_projects_do_not_count() -> R {
        let (counter, action) = after("cut", &["a", "b"])?;
        assert_eq!((counter.failures, action), (2, CounterAction::Continue));
        let (counter, action) = after("cut3", &["a", "b", "c"])?;
        assert_eq!((counter.cuts, action), (1, CounterAction::CutFiner));
        Ok(())
    }

    #[test]
    fn the_same_reason_after_a_cut_is_no_movement_and_cuts_run_out() -> R {
        let (_, action) = after("same", &["a", "b", "c", "x", "x", "x"])?;
        let reason = StuckReason::NoMovement;
        assert_eq!(
            action,
            CounterAction::Stuck {
                reason,
                analysis_required: true
            }
        );
        let (_, action) = after("two", &["a", "b", "c", "d", "e", "f", "g", "h", "i"])?;
        let reason = StuckReason::TwoCutsFailed;
        assert_eq!(
            action,
            CounterAction::Stuck {
                reason,
                analysis_required: true
            }
        );
        Ok(())
    }
}
