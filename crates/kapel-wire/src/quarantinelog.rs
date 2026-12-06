//! Test outcomes and quarantine of unstable tests, journaled and replayed (R-150).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_gate::quarantine::{Observed, Quarantine, QuarantineError};
use kapel_journal::Recorded;
use kapel_model::Role;
use serde_json::json;

const OUTCOME: &str = "test_outcome";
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
