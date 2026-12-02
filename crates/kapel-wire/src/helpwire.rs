//! Check triggers and "did not help" marks in the journal; no inbox item is made (R-089, R-097).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_env::helpcount::{CheckStats, MarkError};
use kapel_journal::Recorded;
use kapel_metrics::kind::{CHECK_MARKED, CHECK_TRIGGERED};
use kapel_model::Role;
use serde_json::json;

/// Why a mark was not recorded.
#[derive(Debug)]
pub enum HelpError {
    Mark(MarkError),
    Journal(CoreError),
}

/// Records that the check ran and found something.
pub fn record_trigger(core: &mut Core, project: &str, check: &str) -> Result<(), CoreError> {
    let data = json!({"check": check});
    core.record(draft_in(project, CHECK_TRIGGERED, Role::Program, None, data))
        .map(drop)
}

/// Records a "did not help" mark when it has a reason and a trigger to belong to (R-089, R-097).
pub fn mark_not_helped(
    core: &mut Core,
    project: &str,
    check: &str,
    reason: &str,
    role: Role,
    cause: Option<u64>,
) -> Result<(), HelpError> {
    let of_project: Vec<Recorded> = core
        .events_after(0)
        .iter()
        .filter(|r| r.event().project == project)
        .cloned()
        .collect();
    let counts = kapel_metrics::check_counts(&of_project);
    let count = |names: &[String]| u32::try_from(names.iter().filter(|n| *n == check).count()).unwrap_or(u32::MAX);
    let mut stats = CheckStats {
        triggers: count(&counts.triggers),
        not_helped: count(&counts.marks),
        marks: vec![],
    };
    stats.mark_not_helped(reason).map_err(HelpError::Mark)?;
    let mut marked = draft_in(
        project,
        CHECK_MARKED,
        role,
        None,
        json!({"check": check, "reason": reason}),
    );
    marked.cause = cause;
    core.record(marked).map(drop).map_err(HelpError::Journal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn kinds(core: &Core) -> Vec<&str> {
        core.events_after(0).iter().map(|r| r.event().kind.as_str()).collect()
    }

    #[test]
    fn a_mark_after_a_trigger_is_recorded_and_counted_without_an_inbox_item() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("helpwire", "mark")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_trigger(&mut core, "kapel", "style")?;
        mark_not_helped(&mut core, "kapel", "style", "noise", Role::Center, None).map_err(|e| format!("{e:?}"))?;
        let counts = kapel_metrics::check_counts(core.events_after(0));
        assert_eq!(
            (counts.triggers, counts.marks),
            (vec!["style".to_string()], vec!["style".to_string()])
        );
        assert!(!kinds(&core).iter().any(|k| k.starts_with("inbox_item")));
        Ok(())
    }

    #[test]
    fn a_blank_reason_and_a_mark_without_a_trigger_record_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("helpwire", "refuse")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_trigger(&mut core, "kapel", "style")?;
        let before = core.events_after(0).len();
        let blank = mark_not_helped(&mut core, "kapel", "style", " ", Role::Center, None);
        assert!(matches!(blank, Err(HelpError::Mark(MarkError::EmptyReason))));
        let none = mark_not_helped(&mut core, "kapel", "leaks", "noise", Role::Center, None);
        assert!(matches!(none, Err(HelpError::Mark(MarkError::MoreMarksThanTriggers))));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }
}
