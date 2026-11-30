//! Cost of a merged unit in tokens by role, and the share of runs that did not end in a merge (R-105).

use crate::MetricValue;
use kapel_model::Role;
use std::collections::BTreeSet;

/// One token report: the unit it belongs to, who spent the tokens, and how many.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenRecord {
    pub unit: String,
    pub role: Role,
    pub tokens: u64,
    /// The session number the report came from, when known.
    pub session: Option<String>,
}

/// The roles the cost is split by; program and owner fall into `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostRole {
    Center,
    SubCenter,
    Executor,
    Reviewer,
    Other,
}

/// Tokens of merged units by role, and how many units merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UnitCost {
    pub center: u64,
    pub sub_center: u64,
    pub executor: u64,
    pub reviewer: u64,
    pub other: u64,
    pub merged_units: u64,
}

impl UnitCost {
    /// Tokens of the role per merged unit; None when no unit merged.
    pub fn per_merged_unit(&self, role: CostRole) -> Option<f64> {
        let tokens = match role {
            CostRole::Center => self.center,
            CostRole::SubCenter => self.sub_center,
            CostRole::Executor => self.executor,
            CostRole::Reviewer => self.reviewer,
            CostRole::Other => self.other,
        };
        (self.merged_units > 0).then(|| tokens as f64 / self.merged_units as f64)
    }
}

/// Sums the tokens of merged units only; a center record of a session in `subcenters` counts as sub-center.
pub fn unit_cost(records: &[TokenRecord], merged: &BTreeSet<String>, subcenters: &BTreeSet<String>) -> UnitCost {
    let mut cost = UnitCost {
        merged_units: merged.len() as u64,
        ..UnitCost::default()
    };
    for rec in records.iter().filter(|r| merged.contains(&r.unit)) {
        let is_sub = rec.session.as_ref().is_some_and(|s| subcenters.contains(s));
        let slot = match rec.role {
            Role::Center if is_sub => &mut cost.sub_center,
            Role::Center => &mut cost.center,
            Role::Executor => &mut cost.executor,
            Role::Reviewer => &mut cost.reviewer,
            Role::Program | Role::Owner => &mut cost.other,
        };
        *slot += rec.tokens;
    }
    cost
}

/// The share of finished runs whose unit is not merged.
pub fn unmerged_run_share(finished_units: &[String], merged: &BTreeSet<String>) -> MetricValue {
    let whole = finished_units.len() as u64;
    if whole == 0 {
        return MetricValue::NoData;
    }
    let part = finished_units.iter().filter(|u| !merged.contains(*u)).count() as u64;
    MetricValue::Share { part, whole }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(unit: &str, role: Role, tokens: u64) -> TokenRecord {
        TokenRecord {
            unit: unit.to_string(),
            role,
            tokens,
            session: None,
        }
    }

    fn set(units: &[&str]) -> BTreeSet<String> {
        units.iter().map(|u| u.to_string()).collect()
    }

    #[test]
    fn per_unit_values_of_two_merged_units() {
        let records = [
            rec("U-1", Role::Center, 100),
            rec("U-1", Role::Executor, 1000),
            rec("U-2", Role::Executor, 3000),
            rec("U-2", Role::Reviewer, 200),
            rec("U-2", Role::Program, 10),
        ];
        let cost = unit_cost(&records, &set(&["U-1", "U-2"]), &set(&[]));
        assert_eq!(cost.per_merged_unit(CostRole::Center), Some(50.0));
        assert_eq!(cost.per_merged_unit(CostRole::Executor), Some(2000.0));
        assert_eq!(cost.per_merged_unit(CostRole::Reviewer), Some(100.0));
        assert_eq!(cost.per_merged_unit(CostRole::Other), Some(5.0));
    }

    #[test]
    fn unmerged_tokens_are_not_counted() {
        let records = [rec("U-1", Role::Executor, 10), rec("U-9", Role::Executor, 500)];
        let cost = unit_cost(&records, &set(&["U-1"]), &set(&[]));
        assert_eq!(cost.executor, 10);
    }

    #[test]
    fn center_record_of_a_subcenter_session_counts_as_sub_center() {
        let sub = TokenRecord {
            session: Some("7".to_string()),
            ..rec("U-1", Role::Center, 40)
        };
        let other = TokenRecord {
            session: Some("8".to_string()),
            ..rec("U-1", Role::Center, 5)
        };
        let records = [sub, other, rec("U-1", Role::Center, 3)];
        let cost = unit_cost(&records, &set(&["U-1"]), &set(&["7"]));
        assert_eq!(cost.sub_center, 40);
        assert_eq!(cost.center, 8);
        assert_eq!(cost.per_merged_unit(CostRole::SubCenter), Some(40.0));
    }

    #[test]
    fn no_merged_unit_gives_none() {
        let cost = unit_cost(&[rec("U-1", Role::Center, 5)], &set(&[]), &set(&[]));
        assert_eq!(cost.per_merged_unit(CostRole::Center), None);
    }

    #[test]
    fn one_unmerged_run_in_four() {
        let runs: Vec<String> = ["U-1", "U-1", "U-2", "U-3"].iter().map(|u| u.to_string()).collect();
        let value = unmerged_run_share(&runs, &set(&["U-1", "U-2"]));
        assert_eq!(value, MetricValue::Share { part: 1, whole: 4 });
        assert_eq!(unmerged_run_share(&[], &set(&[])), MetricValue::NoData);
    }
}
