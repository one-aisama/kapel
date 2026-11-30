//! A merge outcome moves the merged units to Merged and the failed one to RolledBack (R-041, R-075, R-099).

use crate::merge::{record_failure_by, record_merge_by};
use crate::status::{MoveRecordError, record_move};
use kapel_core::core::Core;
use kapel_journal::State;
use kapel_merge::queue::{Admitted, Failed};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, check_move};
use std::collections::HashMap;

const PROOF: MoveProof = MoveProof {
    merged: true,
    full_run_green: false,
};

/// Records the merged events, then moves every merged unit (in the merge queue) to Merged.
pub fn apply_merge(core: &mut Core, adm: &Admitted, starters: &HashMap<String, String>) -> Result<(), MoveRecordError> {
    record_merge_by(core, adm, starters)?;
    for entry in &adm.merged {
        record_move(core, &entry.unit, UnitStatus::Merged, Role::Program, &PROOF)?;
    }
    Ok(())
}

/// Records merge_failed, then moves the removed unit to RolledBack when that move is legal from its status.
pub fn apply_merge_failure(
    core: &mut Core,
    f: &Failed,
    starters: &HashMap<String, String>,
) -> Result<(), MoveRecordError> {
    record_failure_by(core, f, starters)?;
    let unit = &f.removed.unit;
    let current = State::from_events(core.events_after(0)).status(unit);
    if check_move(current, UnitStatus::RolledBack, Role::Program, &PROOF).is_ok() {
        record_move(core, unit, UnitStatus::RolledBack, Role::Program, &PROOF)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use UnitStatus::{AtGate, InList, InMergeQueue, Running};
    use kapel_merge::queue::{Check, Entry, Queue};

    type R = Result<(), MoveRecordError>;

    fn setup(name: &str, steps: &[UnitStatus]) -> Result<(Core, Queue, Check, std::path::PathBuf), MoveRecordError> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-mergeapply-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| kapel_core::core::CoreError::JournalFault(e.to_string()))?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let mut q = Queue::new("m0");
        for i in 1..=2 {
            let unit = format!("U-{i}");
            for s in steps {
                record_move(&mut core, &unit, *s, Role::Program, &PROOF)?;
            }
            let entry = Entry {
                unit,
                change: format!("c{i}"),
            };
            q.push(entry).map_err(|_| kapel_core::core::CoreError::SeqExhausted)?;
        }
        let check = Check {
            base: "m0".into(),
            stack: vec!["c1".into(), "c2".into()],
        };
        Ok((core, q, check, dir))
    }

    #[test]
    fn admitted_units_show_merged_and_events_keep_merge_order() -> R {
        let (mut core, mut q, check, dir) = setup("ok", &[InList, Running, AtGate, InMergeQueue])?;
        let adm = q
            .admit(&check, true)
            .map_err(|_| kapel_core::core::CoreError::SeqExhausted)?;
        apply_merge(&mut core, &adm, &HashMap::new())?;
        let statuses: Vec<_> = core.units().iter().map(|u| u.status).collect();
        let merged: Vec<_> = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "merged")
            .map(|r| r.event().unit.clone())
            .collect();
        let _ = std::fs::remove_dir_all(dir);
        assert_eq!(statuses, vec![Some(UnitStatus::Merged); 2]);
        assert_eq!(merged, vec![Some("U-1".to_string()), Some("U-2".to_string())]);
        Ok(())
    }

    #[test]
    fn failure_rolls_back_the_removed_unit_and_records_merge_failed() -> R {
        let (mut core, mut q, check, dir) = setup("fail", &[InList, Running, AtGate, InMergeQueue])?;
        let adm = q
            .admit(&check, true)
            .map_err(|_| kapel_core::core::CoreError::SeqExhausted)?;
        apply_merge(&mut core, &adm, &HashMap::new())?;
        let f = Failed {
            removed: adm.merged[1].clone(),
            recheck: vec![],
            counter_delta: 1,
        };
        apply_merge_failure(&mut core, &f, &HashMap::new())?;
        let statuses: Vec<_> = core.units().iter().map(|u| u.status).collect();
        let failed = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "merge_failed")
            .count();
        let _ = std::fs::remove_dir_all(dir);
        assert_eq!(statuses, vec![Some(UnitStatus::Merged), Some(UnitStatus::RolledBack)]);
        assert_eq!(failed, 1);
        Ok(())
    }

    #[test]
    fn failure_of_a_queued_unit_keeps_it_queued_without_error() -> R {
        let (mut core, mut q, check, dir) = setup("queued", &[InList, Running, AtGate, InMergeQueue])?;
        let f = q
            .fail(&check, "c2")
            .map_err(|_| kapel_core::core::CoreError::SeqExhausted)?;
        let result = apply_merge_failure(&mut core, &f, &HashMap::new());
        let events = core.events_after(0);
        let failed = events.iter().filter(|r| r.event().kind == "merge_failed").count();
        let rolled = events
            .iter()
            .any(|r| r.event().data.as_ref().is_some_and(|d| d["status"] == "rolled_back"));
        let status = core.units().iter().map(|u| u.status).next_back();
        let _ = std::fs::remove_dir_all(dir);
        result?;
        assert_eq!(failed, 1);
        assert!(!rolled);
        assert_eq!(status, Some(Some(InMergeQueue)));
        Ok(())
    }
}
