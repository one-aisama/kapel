//! Wiring of the usage counter to the journal.

use crate::base::draft_in;
use crate::merge::record_failure;
use crate::status::{MoveRecordError, record_move_in};
use kapel_core::core::{Core, CoreError};
use kapel_gate::counter::{CounterAction, CounterSettings, UnitCounter};
use kapel_journal::Recorded;
use kapel_merge::queue::Failed;
use kapel_metrics::settings::Settings;
use kapel_model::{Role, RunOutcome, UnitStatus};
use kapel_plan::MoveProof;
use serde_json::json;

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

/// Records the failure count of a unit and the advised action, for the center to read (R-048, R-075).
pub fn record_counter(core: &mut Core, project: &str, unit: &str, settings: &Settings) -> Result<(), CoreError> {
    let mut limits = CounterSettings::default();
    if let Some(attempts) = settings.get("stuck_red_attempts") {
        limits.threshold = u32::try_from(attempts).unwrap_or(u32::MAX);
    }
    let (counter, action) = counter_from_events(core.events_after(0), project, unit, &limits);
    let action = match action {
        CounterAction::Continue => "continue",
        CounterAction::CutFiner => "cut_finer",
        CounterAction::Stuck { .. } => "stuck",
    };
    let data = json!({"failures": counter.failures, "action": action});
    core.record(draft_in(project, "unit_counter", Role::Program, Some(unit), data))
        .map(drop)
}

/// Why a failed merge was not fully handled; the failure itself stays recorded when the move is the cause.
#[derive(Debug)]
pub enum MergeFailError {
    Core(CoreError),
    Move(MoveRecordError),
}

/// Records the failure, moves the culprit to rolled back and returns the counter action (R-041, R-075, R-099).
pub fn on_merge_failed(
    core: &mut Core,
    project: &str,
    f: &Failed,
    settings: &CounterSettings,
    proof: &MoveProof,
) -> Result<CounterAction, MergeFailError> {
    record_failure(core, project, f).map_err(MergeFailError::Core)?;
    let unit = &f.removed.unit;
    record_move_in(core, project, unit, UnitStatus::RolledBack, Role::Program, proof).map_err(MergeFailError::Move)?;
    Ok(counter_from_events(core.events_after(0), project, unit, settings).1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_core::core::{Core, CoreError};
    use kapel_journal::State;
    use kapel_merge::queue::{Check, Entry, Queue};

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
        let action = on_merge_failed(&mut core, "p", &failed("c1")?, &CounterSettings::default(), &NONE);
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
        let action = on_merge_failed(&mut core, "p", &failed("c2")?, &CounterSettings::default(), &NONE);
        assert!(matches!(action, Ok(CounterAction::CutFiner)));
        Ok(())
    }
}
