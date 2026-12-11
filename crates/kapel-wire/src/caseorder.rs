//! The order in which the open cases get their center calls: no kind starves another (R-014, R-111).

use crate::centercase::{Case, CaseKind};
use crate::safetynet::spots_without_net;
use kapel_journal::Recorded;
use kapel_plan::PlanFile;
use std::collections::HashMap;

/// A case passed over by this many center calls goes first.
const PASSED_OVER: usize = 3;

/// The open cases in the order of their calls: passed-over cases first, oldest first, the others as given;
/// then a safety net goes before the first failed run of a unit that waits for its spot.
pub fn call_order(events: &[Recorded], project: &str, plan: &PlanFile, mut cases: Vec<Case>) -> Vec<Case> {
    // The seqs of the project's calls, ascending, and the latest call of each case.
    let mut calls = Vec::new();
    let mut latest = HashMap::new();
    for event in events.iter().map(Recorded::event) {
        if event.project == project && event.kind == "center_called" {
            calls.push(event.seq);
            if let (Some(unit), Some(cause)) = (event.unit.as_deref(), event.cause) {
                latest.insert((unit, cause), event.seq);
            }
        }
    }
    let passed_over = |case: &Case| {
        let own = latest.get(&(case.unit.as_str(), case.seq)).copied();
        let since = own.unwrap_or(0).max(case.seq);
        calls.len() - calls.partition_point(|seq| *seq <= since) >= PASSED_OVER
    };
    // The sort is stable: the cases that were not passed over keep the given order.
    cases.sort_by_key(|case| {
        if passed_over(case) {
            (false, case.seq)
        } else {
            (true, 0)
        }
    });
    for at in 0..cases.len() {
        let Some(net) = cases.get(at).filter(|case| case.kind == CaseKind::SafetyNet) else {
            continue;
        };
        let spot = std::slice::from_ref(&net.unit);
        let waits = |case: &Case| {
            let mut units = plan.units.iter().filter(|unit| unit.id == case.unit);
            units.any(|unit| !spots_without_net(&unit.files, spot, &[]).is_empty())
        };
        let mut before = cases.iter().take(at);
        let first = before.position(|case| case.kind == CaseKind::RunFailed && waits(case));
        if let Some(moved) = first.and_then(|first| cases.get_mut(first..=at)) {
            moved.rotate_right(1);
        }
    }
    cases
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_plan::parse_plan;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// The units of the cases in call order, after the center calls given as (unit, cause).
    fn order(
        name: &str,
        calls: &[(&str, u64)],
        cases: &[(&str, CaseKind, u64)],
    ) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let dir = TestDir::new("caseorder", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (unit, cause) in calls {
            let mut event = draft_in("web", "center_called", Role::Program, Some(unit), json!({}));
            event.cause = Some(*cause);
            core.record(event)?;
        }
        let mut text = "wave=1\n".to_string();
        for (unit, file) in [("U-1", "src/a.rs"), ("U-2", "b.rs")] {
            text += &format!("[[unit]]\nid='{unit}'\nitem='A'\ntitle='t'\nfiles=['{file}']\nsize=1\nwhat='w'\n");
        }
        let cases = cases.iter().map(|(unit, kind, seq)| Case {
            unit: unit.to_string(),
            kind: *kind,
            seq: *seq,
        });
        let ordered = call_order(
            core.events_after(0),
            "web",
            &parse_plan(&text).map_err(|e| format!("{e:?}"))?,
            cases.collect(),
        );
        Ok(ordered.into_iter().map(|case| case.unit).collect())
    }

    #[test]
    fn a_case_passed_over_three_times_goes_first() -> R {
        let cases = [("U-8", CaseKind::Stuck, 9), ("U-9", CaseKind::Question, 0)];
        let calls = [("x", 1), ("x", 1), ("x", 1)];
        assert_eq!(order("two", &calls[..2], &cases)?, ["U-8", "U-9"]);
        assert_eq!(order("three", &calls, &cases)?, ["U-9", "U-8"]);
        let own = [("x", 1), ("x", 1), ("U-9", 0), ("x", 1), ("x", 1)];
        assert_eq!(order("own", &own, &cases)?, ["U-8", "U-9"]);
        let two = [
            ("U-8", CaseKind::Stuck, 9),
            ("U-7", CaseKind::Edit, 2),
            ("U-9", CaseKind::Question, 1),
        ];
        let six = [("x", 1); 6];
        assert_eq!(order("oldest", &six, &two)?, ["U-9", "U-7", "U-8"]);
        Ok(())
    }

    #[test]
    fn a_safety_net_goes_before_the_failed_run_that_waits_for_it() -> R {
        let cases = [
            ("U-2", CaseKind::RunFailed, 1),
            ("U-1", CaseKind::Stuck, 2),
            ("U-1", CaseKind::RunFailed, 3),
            ("src/", CaseKind::SafetyNet, 4),
        ];
        assert_eq!(order("net", &[], &cases)?, ["U-2", "U-1", "src/", "U-1"]);
        Ok(())
    }
}
