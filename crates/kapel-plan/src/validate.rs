//! Plan validation: ids, parents, items and dependencies of units.

use crate::PlanFile;
use std::collections::HashSet;
use std::fmt;

/// One finding of `validate_plan`; every variant carries the id involved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanIssue {
    DuplicateId(String),
    ItemWithoutParent(String),
    UnknownParent(String),
    UnitWithoutItem(String),
    UnknownDependency(String),
}

impl fmt::Display for PlanIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateId(id) => write!(f, "{id}: duplicate id"),
            Self::ItemWithoutParent(id) => write!(f, "{id}: item has no parent"),
            Self::UnknownParent(id) => write!(f, "{id}: parent is unknown"),
            Self::UnitWithoutItem(id) => write!(f, "{id}: unit item does not exist"),
            Self::UnknownDependency(id) => write!(f, "{id}: dependency is unknown"),
        }
    }
}

fn duplicates<'a>(ids: impl Iterator<Item = &'a str>, out: &mut Vec<PlanIssue>) {
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            out.push(PlanIssue::DuplicateId(id.to_string()));
        }
    }
}

/// Return all findings about ids, parents, units and dependencies.
pub fn validate_plan(plan: &PlanFile, known_requirements: &[String]) -> Vec<PlanIssue> {
    let mut out = Vec::new();
    duplicates(plan.items.iter().map(|i| i.id.as_str()), &mut out);
    duplicates(plan.units.iter().map(|u| u.id.as_str()), &mut out);
    for item in &plan.items {
        if item.parent.is_empty() {
            out.push(PlanIssue::ItemWithoutParent(item.id.clone()));
        }
        for p in &item.parent {
            let known = if p.starts_with("R-") {
                known_requirements.contains(p)
            } else {
                plan.items.iter().any(|o| o.id == *p && o.id != item.id)
            };
            if !known {
                out.push(PlanIssue::UnknownParent(item.id.clone()));
            }
        }
    }
    for u in &plan.units {
        if !plan.items.iter().any(|i| i.id == u.item) {
            out.push(PlanIssue::UnitWithoutItem(u.id.clone()));
        }
        for d in &u.deps {
            if !plan.units.iter().any(|o| o.id == *d) {
                out.push(PlanIssue::UnknownDependency(u.id.clone()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CutKind, Item, Settings, Unit};

    fn item(id: &str, parent: &[&str]) -> Item {
        let parent = parent.iter().map(|s| s.to_string()).collect();
        Item {
            id: id.into(),
            title: String::new(),
            parent,
            wave: 1,
            unclear: false,
            view: false,
        }
    }

    fn unit(id: &str, item: &str, deps: &[&str]) -> Unit {
        let deps = deps.iter().map(|s| s.to_string()).collect();
        Unit {
            id: id.into(),
            item: item.into(),
            title: String::new(),
            deps,
            files: vec![],
            size: 1,
            check: String::new(),
            what: String::new(),
            cut: CutKind::Vertical,
            contract: None,
        }
    }

    fn plan(items: Vec<Item>, units: Vec<Unit>) -> PlanFile {
        PlanFile {
            wave: 1,
            settings: Settings::default(),
            items,
            units,
        }
    }

    fn check(units: Vec<Unit>) -> Vec<PlanIssue> {
        validate_plan(&plan(vec![item("P-1", &["R-001"])], units), &["R-001".to_string()])
    }

    #[test]
    fn valid_plan_has_no_issues() {
        let units = vec![unit("U-1", "P-1", &[]), unit("U-2", "P-1", &["U-1"])];
        assert!(check(units).is_empty());
    }

    #[test]
    fn duplicate_unit_ids_are_reported() {
        let got = check(vec![unit("U-1", "P-1", &[]), unit("U-1", "P-1", &[])]);
        assert_eq!(got, [PlanIssue::DuplicateId("U-1".into())]);
    }

    #[test]
    fn item_parents_must_be_other_items() {
        let ok = plan(vec![item("P-1", &["R-001"]), item("P-2", &["P-1"])], vec![]);
        assert!(validate_plan(&ok, &["R-001".to_string()]).is_empty());
        let bad = plan(vec![item("P-1", &["P-1"]), item("P-2", &["P-9"])], vec![]);
        let want = [
            PlanIssue::UnknownParent("P-1".into()),
            PlanIssue::UnknownParent("P-2".into()),
        ];
        assert_eq!(validate_plan(&bad, &[]), want);
    }

    #[test]
    fn each_kind_is_reported() {
        let p = plan(
            vec![item("P-1", &[]), item("P-1", &["R-9"])],
            vec![unit("U-1", "P-9", &["U-7"])],
        );
        let got = validate_plan(&p, &[]);
        let want = [
            PlanIssue::DuplicateId("P-1".into()),
            PlanIssue::ItemWithoutParent("P-1".into()),
            PlanIssue::UnknownParent("P-1".into()),
            PlanIssue::UnitWithoutItem("U-1".into()),
            PlanIssue::UnknownDependency("U-1".into()),
        ];
        assert_eq!(got, want);
        assert_eq!(want[2].to_string(), "P-1: parent is unknown");
    }
}
