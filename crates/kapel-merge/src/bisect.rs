//! Bisection of a red snapshot to the guilty merge, and the rollback plan.

use crate::queue::Entry;
use kapel_model::UnitStatus;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merge {
    pub unit: String,
    pub change: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Green,
    Red,
    NoResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BisectError {
    Empty,
    NotReproducible,
    Inconclusive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guilty {
    pub index: usize,
    pub unit: String,
    pub change: String,
    pub probes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackPlan {
    pub revert_change: String,
    pub unit_move: (UnitStatus, UnitStatus),
    pub fix_unit_id: String,
    pub remove_done_mark: bool,
}

/// Find the first merge after which the check is red; the empty prefix is assumed green.
pub fn find_guilty<F: FnMut(&[String]) -> Verdict>(merges: &[Merge], mut probe: F) -> Result<Guilty, BisectError> {
    if merges.is_empty() {
        return Err(BisectError::Empty);
    }
    let ids: Vec<String> = merges.iter().map(|m| m.change.clone()).collect();
    let mut probes = 1;
    match probe(&ids) {
        Verdict::Green => return Err(BisectError::NotReproducible),
        Verdict::NoResult => return Err(BisectError::Inconclusive),
        Verdict::Red => {}
    }
    let (mut green, mut red) = (0, ids.len());
    while red - green > 1 {
        let mid = green + (red - green) / 2;
        probes += 1;
        match probe(&ids[..mid]) {
            Verdict::Green => green = mid,
            Verdict::Red => red = mid,
            Verdict::NoResult => return Err(BisectError::Inconclusive),
        }
    }
    let m = &merges[red - 1];
    Ok(Guilty {
        index: red - 1,
        unit: m.unit.clone(),
        change: m.change.clone(),
        probes,
    })
}

/// Plan the rollback data; the caller edits the plan.
pub fn plan_rollback(guilty: &Guilty, was_done: bool, fix_id: &str) -> RollbackPlan {
    let from = if was_done { UnitStatus::Done } else { UnitStatus::Merged };
    RollbackPlan {
        revert_change: format!("revert-{}", guilty.change),
        unit_move: (from, UnitStatus::RolledBack),
        fix_unit_id: fix_id.to_string(),
        remove_done_mark: was_done,
    }
}

/// The queue entry that carries the revert through the merge queue.
pub fn rollback_entry(guilty: &Guilty) -> Entry {
    Entry {
        unit: format!("{}-rollback", guilty.unit),
        change: format!("revert-{}", guilty.change),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merges(n: usize) -> Vec<Merge> {
        (1..=n)
            .map(|i| Merge {
                unit: format!("U-{i}"),
                change: format!("c{i}"),
            })
            .collect()
    }

    /// Red when the prefix has at least `bad` merges (1-based position of the breaking one).
    fn run(n: usize, bad: usize) -> (Result<Guilty, BisectError>, usize) {
        let mut calls = 0;
        let r = find_guilty(&merges(n), |p| {
            calls += 1;
            if p.len() >= bad { Verdict::Red } else { Verdict::Green }
        });
        (r, calls)
    }

    #[test]
    fn third_of_four_breaks() {
        let (r, calls) = run(4, 3);
        let g = r.unwrap_or_else(|e| unreachable!("{e:?}"));
        assert_eq!((g.index, g.unit.as_str(), g.change.as_str()), (2, "U-3", "c3"));
        assert!(g.probes <= 3 && g.probes == calls);
    }

    #[test]
    fn first_last_and_single() {
        assert_eq!(run(4, 1).0.map(|g| g.index), Ok(0));
        assert_eq!(run(4, 4).0.map(|g| g.index), Ok(3));
        let (r, calls) = run(1, 1);
        assert_eq!(r.map(|g| g.index), Ok(0));
        assert_eq!(calls, 1);
    }

    #[test]
    fn errors() {
        assert_eq!(find_guilty(&[], |_| Verdict::Red), Err(BisectError::Empty));
        assert_eq!(run(3, 99).0, Err(BisectError::NotReproducible));
        let r = find_guilty(
            &merges(4),
            |p| {
                if p.len() == 4 { Verdict::Red } else { Verdict::NoResult }
            },
        );
        assert_eq!(r, Err(BisectError::Inconclusive));
    }

    #[test]
    fn rollback_plans_and_entry() {
        let g = Guilty {
            index: 2,
            unit: "U-3".into(),
            change: "c3".into(),
            probes: 3,
        };
        let p = plan_rollback(&g, false, "U-900");
        assert_eq!(p.unit_move, (UnitStatus::Merged, UnitStatus::RolledBack));
        assert!(!p.remove_done_mark);
        assert_eq!(
            (p.revert_change.as_str(), p.fix_unit_id.as_str()),
            ("revert-c3", "U-900")
        );
        let p = plan_rollback(&g, true, "U-900");
        assert_eq!(p.unit_move, (UnitStatus::Done, UnitStatus::RolledBack));
        assert!(p.remove_done_mark);
        let e = rollback_entry(&g);
        assert_eq!((e.unit.as_str(), e.change.as_str()), ("U-3-rollback", "revert-c3"));
    }
}
