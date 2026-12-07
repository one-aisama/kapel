//! Wiring of the usage counter to the journal.

use crate::base::draft_in;
use crate::buildloop::LoopError;
use crate::mergeapply::apply_merge_failure;
use crate::unitcounter::unit_counter;
use kapel_core::core::Core;
use kapel_gate::counter::{CounterAction, CounterSettings, UnitCounter};
use kapel_journal::Recorded;
use kapel_merge::queue::Failed;
use kapel_model::{Role, RunOutcome};
use serde_json::json;
use std::collections::HashMap;

/// Rebuilds the failure counter of one unit from its `merge_failed` events, in journal order (R-048, R-059, R-075).
pub fn counter_from_events(
    events: &[Recorded],
    project: &str,
    unit: &str,
    settings: &CounterSettings,
) -> (UnitCounter, CounterAction) {
    let mut counter = UnitCounter::default();
    let mut action = CounterAction::Continue;
    let failed = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "merge_failed" && e.project == project && e.unit.as_deref() == Some(unit));
    for _ in failed {
        action = counter.record(settings, "merge", RunOutcome::Red, &["merge".to_string()]);
    }
    (counter, action)
}

/// Records the failure count of a unit and the action the journaled limits give, for the center to read (R-048, R-075).
pub fn record_counter(core: &mut Core, project: &str, unit: &str, action: &CounterAction) -> Result<(), LoopError> {
    let failures = unit_counter(core.events_after(0), project, unit)?.counter.failures;
    let action = match action {
        CounterAction::Continue => "continue",
        CounterAction::CutFiner => "cut_finer",
        CounterAction::Stuck { .. } => "stuck",
    };
    let data = json!({"failures": failures, "action": action});
    core.record(draft_in(project, "unit_counter", Role::Program, Some(unit), data))?;
    Ok(())
}

/// The one path of a failed merge: records the failure, rolls the unit back when that move is legal and returns
/// the action of its counter, read with the journaled limits of the project (R-041, R-048, R-075, R-099).
pub fn on_merge_failed(
    core: &mut Core,
    project: &str,
    f: &Failed,
    starters: &HashMap<String, String>,
) -> Result<CounterAction, LoopError> {
    apply_merge_failure(core, project, f, starters)?;
    Ok(unit_counter(core.events_after(0), project, &f.removed.unit)?.action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::record_failure;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_core::core::CoreError;
    use kapel_journal::State;
    use kapel_merge::queue::{Check, Entry, Queue};
    use kapel_model::UnitStatus;
    use kapel_plan::MoveProof;

    /// Records one merge failure per name in `culprits` ("c1" is unit U-1) and returns the journal events.
    fn journal(name: &str, culprits: &[&str]) -> Result<Vec<Recorded>, CoreError> {
        let dir = TestDir::new("counter", name).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        for culprit in culprits {
            let mut q = Queue::new("m0");
            for i in 1..=2 {
                let entry = Entry {
                    unit: format!("U-{i}"),
                    change: format!("c{i}"),
                };
                q.push(entry).map_err(|_| CoreError::SeqExhausted)?;
            }
            let check = Check {
                base: "m0".into(),
                stack: vec!["c1".into(), "c2".into()],
            };
            let failed = q.fail(&check, culprit).map_err(|_| CoreError::SeqExhausted)?;
            record_failure(&mut core, "p", &failed)?;
        }
        Ok(core.events_after(0).to_vec())
    }

    #[test]
    fn below_the_threshold_gives_continue() -> Result<(), CoreError> {
        let events = journal("below", &["c1", "c1"])?;
        let (counter, action) = counter_from_events(&events, "p", "U-1", &CounterSettings::default());
        assert_eq!((counter.failures, action), (2, CounterAction::Continue));
        Ok(())
    }

    #[test]
    fn reaching_the_threshold_gives_cut_finer() -> Result<(), CoreError> {
        let events = journal("reach", &["c1", "c1", "c1"])?;
        let (counter, action) = counter_from_events(&events, "p", "U-1", &CounterSettings::default());
        assert_eq!((counter.cuts, action), (1, CounterAction::CutFiner));
        Ok(())
    }

    #[test]
    fn events_of_another_unit_are_ignored() -> Result<(), CoreError> {
        let events = journal("other", &["c1", "c2", "c2", "c2"])?;
        let (counter, action) = counter_from_events(&events, "p", "U-1", &CounterSettings::default());
        assert_eq!((counter.failures, action), (1, CounterAction::Continue));
        let (none, action) = counter_from_events(&events, "p", "U-9", &CounterSettings::default());
        assert_eq!((none, action), (UnitCounter::default(), CounterAction::Continue));
        Ok(())
    }

    #[test]
    fn projects_sharing_a_unit_id_keep_separate_counters() -> Result<(), CoreError> {
        let dir = TestDir::new("counter", "projects").map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        for project in ["p", "q", "q"] {
            record_failure(&mut core, project, &failed("c1")?)?;
        }
        let settings = CounterSettings::default();
        assert_eq!(
            counter_from_events(core.events_after(0), "p", "U-1", &settings)
                .0
                .failures,
            1
        );
        assert_eq!(
            counter_from_events(core.events_after(0), "q", "U-1", &settings)
                .0
                .failures,
            2
        );
        Ok(())
    }

    #[test]
    fn the_same_journal_replayed_twice_gives_equal_counters() -> Result<(), CoreError> {
        let events = journal("twice", &["c1", "c1", "c1", "c1"])?;
        let settings = CounterSettings::default();
        assert_eq!(
            counter_from_events(&events, "p", "U-1", &settings),
            counter_from_events(&events, "p", "U-1", &settings)
        );
        Ok(())
    }

    const NONE: MoveProof = MoveProof {
        merged: false,
        full_run_green: false,
    };

    fn failed(culprit: &str) -> Result<Failed, CoreError> {
        let mut q = Queue::new("m0");
        for i in 1..=2 {
            let entry = Entry {
                unit: format!("U-{i}"),
                change: format!("c{i}"),
            };
            q.push(entry).map_err(|_| CoreError::SeqExhausted)?;
        }
        let check = Check {
            base: "m0".into(),
            stack: vec!["c1".into(), "c2".into()],
        };
        q.fail(&check, culprit).map_err(|_| CoreError::SeqExhausted)
    }

    fn merged_core(name: &str, unit: &str) -> Result<(TestDir, Core), CoreError> {
        let dir = TestDir::new("onfail", name).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let path = [UnitStatus::InList, UnitStatus::Running, UnitStatus::AtGate];
        for to in path.into_iter().chain([UnitStatus::InMergeQueue, UnitStatus::Merged]) {
            record_move_in(&mut core, "p", unit, to, Role::Program, &NONE).map_err(|_| CoreError::SeqExhausted)?;
        }
        Ok((dir, core))
    }

    #[test]
    fn a_failure_after_merge_rolls_the_unit_back_and_continues() -> Result<(), CoreError> {
        let (_dir, mut core) = merged_core("first", "U-1")?;
        let action = on_merge_failed(&mut core, "p", &failed("c1")?, &HashMap::new());
        assert!(matches!(action, Ok(CounterAction::Continue)));
        assert!(core.events_after(0).iter().any(|r| r.event().kind == "merge_failed"));
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("p", "U-1"), Some(UnitStatus::RolledBack));
        Ok(())
    }

    #[test]
    fn a_failure_past_the_threshold_cuts_finer() -> Result<(), CoreError> {
        let (_dir, mut core) = merged_core("cut", "U-2")?;
        for _ in 0..2 {
            record_failure(&mut core, "p", &failed("c2")?)?;
        }
        let action = on_merge_failed(&mut core, "p", &failed("c2")?, &HashMap::new());
        assert!(matches!(action, Ok(CounterAction::CutFiner)));
        Ok(())
    }
}
