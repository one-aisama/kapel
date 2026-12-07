//! Journal record of a unit rejected by the give-out check, with the conditions named (R-037).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::state::STATUS_KIND;
use kapel_model::Role;
use kapel_plan::{Refusal, RefusalKind};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const REFUSED_KIND: &str = "give_out_refused";

/// Records `give_out_refused` unless the latest one since the unit's latest status move names the
/// same set of conditions. A refusal without a condition (usage threshold) is not recorded here.
pub(crate) fn record_refusal(
    core: &mut Core,
    project: &str,
    unit: &str,
    refusals: &[Refusal],
) -> Result<(), CoreError> {
    record(core, project, unit, refusals, false)
}

/// Like [`record_refusal`], but a repeat must also give the same reasons (the safety-net hold, R-111).
pub(crate) fn record_hold(core: &mut Core, project: &str, unit: &str, hold: &Refusal) -> Result<(), CoreError> {
    record(core, project, unit, std::slice::from_ref(hold), true)
}

fn record(
    core: &mut Core,
    project: &str,
    unit: &str,
    refusals: &[Refusal],
    same_reasons: bool,
) -> Result<(), CoreError> {
    let (conditions, reasons): (Vec<&str>, Vec<&str>) = refusals
        .iter()
        .filter_map(|r| match r.kind {
            RefusalKind::Condition(c) => Some((c.as_str(), r.reason.as_str())),
            RefusalKind::UnknownUnit | RefusalKind::UsageThreshold => None,
        })
        .unzip();
    if conditions.is_empty() {
        return Ok(());
    }
    let latest = core
        .events_after(0)
        .iter()
        .rev()
        .map(|r| r.event())
        .filter(|e| e.project == project && e.unit.as_deref() == Some(unit))
        .find(|e| e.kind == STATUS_KIND || e.kind == REFUSED_KIND);
    let last = latest.filter(|e| e.kind == REFUSED_KIND).and_then(|e| e.data.as_ref());
    let repeats = |key: &str, now: &[&str]| {
        let known: Option<BTreeSet<&str>> = last
            .and_then(|d| d.get(key)?.as_array())
            .map(|a| a.iter().filter_map(Value::as_str).collect());
        known.is_some_and(|k| k == now.iter().copied().collect())
    };
    if repeats("conditions", &conditions) && (!same_reasons || repeats("reasons", &reasons)) {
        return Ok(());
    }
    let data = json!({"conditions": conditions, "reasons": reasons});
    core.record(draft_in(project, REFUSED_KIND, Role::Program, Some(unit), data))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_model::UnitStatus;
    use kapel_plan::{Condition, MoveProof};

    fn refusal(kind: RefusalKind) -> Refusal {
        Refusal {
            kind,
            reason: "why".into(),
        }
    }

    #[test]
    fn a_refusal_is_recorded_again_only_after_a_change_or_a_status_move() {
        let dir = TestDir::new("refusals", "repeat").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let size = refusal(RefusalKind::Condition(Condition::Size));
        let check = refusal(RefusalKind::Condition(Condition::Check));
        let usage = refusal(RefusalKind::UsageThreshold);
        let count = |core: &Core| {
            core.events_after(0)
                .iter()
                .filter(|r| r.event().kind == REFUSED_KIND)
                .count()
        };
        let mut put = |list: &[Refusal], expected: usize| {
            record_refusal(&mut core, "demo", "U-1", list).unwrap();
            assert_eq!(count(&core), expected);
        };
        put(std::slice::from_ref(&usage), 0);
        put(std::slice::from_ref(&size), 1);
        put(&[usage, size.clone()], 1);
        put(&[size.clone(), check.clone()], 2);
        put(&[check, size.clone()], 2);
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        record_move_in(&mut core, "demo", "U-1", UnitStatus::InList, Role::Program, &proof).unwrap();
        record_refusal(&mut core, "demo", "U-1", &[size]).unwrap();
        assert_eq!(count(&core), 3);
        let last = core.events_after(0).last().unwrap().event();
        assert_eq!(last.who.role, Role::Program);
        assert_eq!(last.data, Some(json!({"conditions": ["size"], "reasons": ["why"]})));
    }
}
