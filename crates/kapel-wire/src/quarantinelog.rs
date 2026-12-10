//! Test outcomes and quarantine of unstable tests, journaled and replayed (R-150).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_gate::quarantine::{Observed, Quarantine, QuarantineError};
use kapel_journal::Recorded;
use kapel_model::Role;
use serde_json::json;

const OUTCOME: &str = "test_outcome";
const OUTCOMES: &str = "test_outcomes";
const QUARANTINED: &str = "test_quarantined";

/// Why a quarantine was not recorded.
#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error(transparent)]
    Refused(#[from] QuarantineError),
    #[error(transparent)]
    Core(#[from] CoreError),
}

/// Folds the outcome and quarantine events of one project in journal order.
pub fn replay(events: &[Recorded], project: &str) -> (Observed, Quarantine) {
    let (mut observed, mut quarantine) = (Observed::default(), Quarantine::default());
    for event in events.iter().map(Recorded::event).filter(|e| e.project == project) {
        let text = |key: &str| event.data.as_ref()?.get(key)?.as_str();
        let flag = |key: &str| event.data.as_ref()?.get(key)?.as_bool();
        let names = |key: &str| -> Vec<String> {
            let list = event.data.as_ref().and_then(|d| d.get(key)?.as_array());
            list.into_iter()
                .flatten()
                .filter_map(|n| n.as_str().map(String::from))
                .collect()
        };
        if event.kind == OUTCOMES {
            observed.observe_run(
                text("input").unwrap_or_default(),
                &names("failing"),
                &names("now_passing"),
                &names("not_run"),
            );
            continue;
        }
        match (event.kind.as_str(), text("test"), flag("pass").or(flag("on"))) {
            (OUTCOME, Some(test), Some(pass)) => {
                observed.observe(test, text("input").unwrap_or_default(), pass);
            }
            (QUARANTINED, Some(test), Some(true)) => {
                let item = text("item").unwrap_or_default().to_string();
                let _ = quarantine.put(test, &item, std::slice::from_ref(&item), true);
            }
            (QUARANTINED, Some(test), Some(false)) => quarantine.release(test),
            _ => {}
        }
    }
    (observed, quarantine)
}

/// Builds the data of one compact outcomes event: every failing test, the passing ones whose last outcome differs or is missing, and the known tests the run did not report.
pub fn outcomes_data(observed: &Observed, input: &str, results: &[(String, bool)]) -> serde_json::Value {
    let failing: Vec<&str> = results
        .iter()
        .filter(|(_, pass)| !pass)
        .map(|(n, _)| n.as_str())
        .collect();
    let now_passing: Vec<&str> = results
        .iter()
        .filter(|(n, pass)| *pass && observed.last(n) != Some(true))
        .map(|(n, _)| n.as_str())
        .collect();
    let not_run: Vec<String> = observed
        .known()
        .into_iter()
        .filter(|n| !results.iter().any(|(r, _)| r == n))
        .collect();
    let passed = results.len() - failing.len();
    json!({"input": input, "passed": passed, "failed": failing.len(), "failing": failing, "now_passing": now_passing, "not_run": not_run})
}

/// Takes a test out of the gate with its plan item; a refused one records nothing.
pub fn record_quarantine(
    core: &mut Core,
    project: &str,
    test: &str,
    item: &str,
    known_items: &[String],
    setting_on: bool,
) -> Result<(), RecordError> {
    let (_, mut quarantine) = replay(core.events_after(0), project);
    quarantine.put(test, item, known_items, setting_on)?;
    let data = json!({"test": test, "item": item, "on": true});
    core.record(draft_in(project, QUARANTINED, Role::Program, None, data))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn outcome(core: &mut Core, project: &str, test: &str, input: &str, pass: bool) -> Result<(), CoreError> {
        let data = json!({"test": test, "input": input, "pass": pass});
        core.record(draft_in(project, OUTCOME, Role::Program, None, data))?;
        Ok(())
    }

    #[test]
    fn two_outcomes_on_one_input_give_the_unstable_test() -> R {
        let dir = TestDir::new("quarantinelog", "unstable")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        outcome(&mut core, "p", "t1", "c1", true)?;
        outcome(&mut core, "p", "t1", "c1", false)?;
        outcome(&mut core, "p", "t2", "c1", true)?;
        outcome(&mut core, "p", "t2", "c2", false)?;
        let (observed, _) = replay(core.events_after(0), "p");
        assert_eq!(observed.unstable(), ["t1"]);
        Ok(())
    }

    fn compact(core: &mut Core, project: &str, data: serde_json::Value) -> Result<(), CoreError> {
        core.record(draft_in(project, OUTCOMES, Role::Program, None, data))?;
        Ok(())
    }

    fn run(items: &[(&str, bool)]) -> Vec<(String, bool)> {
        items.iter().map(|(n, p)| (n.to_string(), *p)).collect()
    }

    #[test]
    fn outcomes_data_lists_failing_and_changed_tests_with_counts() {
        let mut observed = Observed::default();
        observed.observe("a", "c0", true);
        observed.observe("b", "c0", false);
        let data = outcomes_data(
            &observed,
            "c1",
            &run(&[("a", true), ("b", true), ("c", true), ("d", false)]),
        );
        assert_eq!(
            data,
            json!({"input": "c1", "passed": 3, "failed": 1, "failing": ["d"], "now_passing": ["b", "c"], "not_run": []})
        );
    }

    #[test]
    fn compact_events_replay_to_the_unstable_test() -> R {
        let dir = TestDir::new("quarantinelog", "compact")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut observed = Observed::default();
        let first = outcomes_data(&observed, "c1", &run(&[("t1", false), ("t2", true)]));
        compact(&mut core, "p", first)?;
        observed = replay(core.events_after(0), "p").0;
        assert!(observed.unstable().is_empty());
        let second = outcomes_data(&observed, "c1", &run(&[("t1", true), ("t2", true)]));
        compact(&mut core, "p", second)?;
        assert_eq!(replay(core.events_after(0), "p").0.unstable(), ["t1"]);
        Ok(())
    }

    fn fold(core: &mut Core, input: &str, items: &[(&str, bool)]) -> Result<Observed, CoreError> {
        let observed = replay(core.events_after(0), "p").0;
        compact(core, "p", outcomes_data(&observed, input, &run(items)))?;
        Ok(replay(core.events_after(0), "p").0)
    }

    #[test]
    fn a_test_of_another_branch_that_did_not_run_is_not_unstable() -> R {
        let dir = TestDir::new("quarantinelog", "other-branch")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        fold(&mut core, "a1", &[("t", false)])?;
        fold(&mut core, "b", &[("u", true)])?;
        fold(&mut core, "a2", &[("t", true)])?;
        let observed = fold(&mut core, "b", &[("u", true)])?;
        assert!(observed.unstable().is_empty());
        Ok(())
    }

    #[test]
    fn a_stopped_run_does_not_make_a_failing_test_unstable() -> R {
        let dir = TestDir::new("quarantinelog", "stopped")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        fold(&mut core, "c0", &[("t", false), ("u", true)])?;
        fold(&mut core, "c", &[("u", true)])?;
        let observed = fold(&mut core, "c", &[("t", false), ("u", true)])?;
        assert!(observed.unstable().is_empty());
        Ok(())
    }

    #[test]
    fn a_real_flake_is_still_unstable() -> R {
        let dir = TestDir::new("quarantinelog", "flake")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        fold(&mut core, "c", &[("t", false)])?;
        let observed = fold(&mut core, "c", &[("t", true)])?;
        assert_eq!(observed.unstable(), ["t"]);
        Ok(())
    }

    #[test]
    fn an_event_without_not_run_carries_the_known_tests() -> R {
        let dir = TestDir::new("quarantinelog", "old-event")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        fold(&mut core, "c0", &[("t", true)])?;
        compact(&mut core, "p", json!({"input": "c", "failing": [], "now_passing": []}))?;
        compact(
            &mut core,
            "p",
            json!({"input": "c", "failing": ["t"], "now_passing": []}),
        )?;
        assert_eq!(replay(core.events_after(0), "p").0.unstable(), ["t"]);
        Ok(())
    }

    #[test]
    fn old_and_compact_events_replay_together() -> R {
        let dir = TestDir::new("quarantinelog", "mixed")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        outcome(&mut core, "p", "t1", "c1", true)?;
        compact(
            &mut core,
            "p",
            json!({"input": "c1", "failing": ["t1"], "now_passing": []}),
        )?;
        outcome(&mut core, "p", "t2", "c1", false)?;
        compact(
            &mut core,
            "p",
            json!({"input": "c1", "failing": [], "now_passing": ["t2"]}),
        )?;
        assert_eq!(replay(core.events_after(0), "p").0.unstable(), ["t1", "t2"]);
        Ok(())
    }

    #[test]
    fn a_refused_quarantine_records_nothing() -> R {
        let dir = TestDir::new("quarantinelog", "refused")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let known = ["P-1".to_string()];
        let before = core.events_after(0).len();
        let no_item = record_quarantine(&mut core, "p", "t1", "P-9", &known, true);
        assert!(matches!(no_item, Err(RecordError::Refused(QuarantineError::NoItem))));
        let off = record_quarantine(&mut core, "p", "t1", "P-1", &known, false);
        assert!(matches!(off, Err(RecordError::Refused(QuarantineError::Off))));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn replay_keeps_projects_apart_and_releases() -> R {
        let dir = TestDir::new("quarantinelog", "apart")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let known = ["P-1".to_string()];
        record_quarantine(&mut core, "p", "t1", "P-1", &known, true)?;
        outcome(&mut core, "q", "t1", "c1", true)?;
        outcome(&mut core, "q", "t1", "c1", false)?;
        let (observed, quarantine) = replay(core.events_after(0), "p");
        assert!(observed.unstable().is_empty());
        assert_eq!(quarantine.out_of_gate(), ["t1"]);
        let (observed, quarantine) = replay(core.events_after(0), "q");
        assert_eq!(
            (observed.unstable(), quarantine.count()),
            (["t1".to_string()].to_vec(), 0)
        );
        let data = json!({"test": "t1", "item": "P-1", "on": false});
        core.record(draft_in("p", QUARANTINED, Role::Program, None, data))?;
        assert_eq!(replay(core.events_after(0), "p").1.count(), 0);
        Ok(())
    }
}
