//! Wiring of the usage counter to the journal.

use kapel_gate::counter::{CounterAction, CounterSettings, UnitCounter};
use kapel_journal::Recorded;
use kapel_model::RunOutcome;

/// Rebuilds the failure counter of one unit from its `merge_failed` events, in journal order (R-048, R-059, R-075).
pub fn counter_from_events(
    events: &[Recorded],
    unit: &str,
    settings: &CounterSettings,
) -> (UnitCounter, CounterAction) {
    let mut counter = UnitCounter::default();
    let mut action = CounterAction::Continue;
    let failed = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "merge_failed" && e.unit.as_deref() == Some(unit));
    for _ in failed {
        action = counter.record(settings, "merge", RunOutcome::Red, &["merge".to_string()]);
    }
    (counter, action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::merge::record_failure;
    use kapel_core::core::{Core, CoreError};
    use kapel_merge::queue::{Check, Entry, Queue};

    /// Records one merge failure per name in `culprits` ("c1" is unit U-1) and returns the journal events.
    fn journal(name: &str, culprits: &[&str]) -> Result<Vec<Recorded>, CoreError> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-counter-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| CoreError::JournalFault(e.to_string()))?;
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
            record_failure(&mut core, &failed)?;
        }
        let events = core.events_after(0).to_vec();
        let _ = std::fs::remove_dir_all(dir);
        Ok(events)
    }

    #[test]
    fn below_the_threshold_gives_continue() -> Result<(), CoreError> {
        let events = journal("below", &["c1", "c1"])?;
        let (counter, action) = counter_from_events(&events, "U-1", &CounterSettings::default());
        assert_eq!((counter.failures, action), (2, CounterAction::Continue));
        Ok(())
    }

    #[test]
    fn reaching_the_threshold_gives_cut_finer() -> Result<(), CoreError> {
        let events = journal("reach", &["c1", "c1", "c1"])?;
        let (counter, action) = counter_from_events(&events, "U-1", &CounterSettings::default());
        assert_eq!((counter.cuts, action), (1, CounterAction::CutFiner));
        Ok(())
    }

    #[test]
    fn events_of_another_unit_are_ignored() -> Result<(), CoreError> {
        let events = journal("other", &["c1", "c2", "c2", "c2"])?;
        let (counter, action) = counter_from_events(&events, "U-1", &CounterSettings::default());
        assert_eq!((counter.failures, action), (1, CounterAction::Continue));
        let (none, action) = counter_from_events(&events, "U-9", &CounterSettings::default());
        assert_eq!((none, action), (UnitCounter::default(), CounterAction::Continue));
        Ok(())
    }

    #[test]
    fn the_same_journal_replayed_twice_gives_equal_counters() -> Result<(), CoreError> {
        let events = journal("twice", &["c1", "c1", "c1", "c1"])?;
        let settings = CounterSettings::default();
        assert_eq!(
            counter_from_events(&events, "U-1", &settings),
            counter_from_events(&events, "U-1", &settings)
        );
        Ok(())
    }
}
