//! Plan validation: ids, parents, items and dependencies of units.

use crate::PlanFile;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::fmt;

/// One finding of `validate_plan`; every variant carries the id involved (and the missing reference).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanIssue {
    DuplicateId(String),
    ItemWithoutParent(String),
    UnknownParent { item: String, parent: String },
    UnitWithoutItem(String),
    UnknownDependency { unit: String, dep: String },
    DependencyCycle(String),
    BlankChange(String),
    ChangeGroupWithoutChange(String),
    UnitRequirementNotParent { unit: String, requirement: String },
}

impl fmt::Display for PlanIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateId(id) => write!(f, "{id}: duplicate id"),
            Self::ItemWithoutParent(id) => write!(f, "{id}: item has no parent"),
            Self::UnknownParent { item, parent } => write!(f, "{item}: parent {parent} is unknown"),
            Self::UnitWithoutItem(id) => write!(f, "{id}: unit item does not exist"),
            Self::UnknownDependency { unit, dep } => write!(f, "{unit}: dependency {dep} is unknown"),
            Self::DependencyCycle(id) => write!(f, "{id}: dependency cycle"),
            Self::BlankChange(id) => write!(f, "{id}: the line for the list of changes is blank"),
            Self::ChangeGroupWithoutChange(id) => {
                write!(f, "{id}: change group without a line for the list of changes")
            }
            Self::UnitRequirementNotParent { unit, requirement } => {
                write!(f, "{unit}: requirement {requirement} is not a parent of its item")
            }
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

/// Unit dependencies as indices into `plan.units`; unknown ids are skipped.
fn edges(plan: &PlanFile) -> Vec<Vec<usize>> {
    let index: HashMap<&str, usize> = plan
        .units
        .iter()
        .enumerate()
        .rev()
        .map(|(i, u)| (u.id.as_str(), i))
        .collect();
    let dep = |d: &String| index.get(d.as_str()).copied();
    plan.units
        .iter()
        .map(|u| u.deps.iter().filter_map(dep).collect())
        .collect()
}

/// Iterative three-colour search; reports one unit id per back edge found.
fn cycles(plan: &PlanFile, out: &mut Vec<PlanIssue>) {
    let adj = edges(plan);
    let mut state = vec![0u8; adj.len()]; // 0 new, 1 on stack, 2 done
    for root in 0..adj.len() {
        if state[root] != 0 {
            continue;
        }
        state[root] = 1;
        let mut stack = vec![(root, 0usize)];
        while let Some((n, k)) = stack.pop() {
            let Some(&next) = adj[n].get(k) else {
                state[n] = 2;
                continue;
            };
            stack.push((n, k + 1));
            match state[next] {
                0 => {
                    state[next] = 1;
                    stack.push((next, 0));
                }
                1 => out.push(PlanIssue::DependencyCycle(plan.units[next].id.clone())),
                _ => {}
            }
        }
    }
}

/// Return all findings about ids, parents, units and dependencies.
///
/// `known_parents` lists the external parents that exist: requirement numbers, `remark:<id>` and
/// `version:<x.y.z>` and `kapel:R-NNN`, each matched as a whole string. Any other parent is the id of another item.
pub fn validate_plan(plan: &PlanFile, known_parents: &[String]) -> Vec<PlanIssue> {
    let mut out = Vec::new();
    duplicates(plan.items.iter().map(|i| i.id.as_str()), &mut out);
    duplicates(plan.units.iter().map(|u| u.id.as_str()), &mut out);
    for item in &plan.items {
        if item.parent.is_empty() {
            out.push(PlanIssue::ItemWithoutParent(item.id.clone()));
        }
        for p in &item.parent {
            let external = ["R-", "remark:", "version:", "kapel:"]
                .iter()
                .any(|prefix| p.starts_with(prefix));
            let known = if external {
                known_parents.contains(p)
            } else {
                plan.items.iter().any(|o| o.id == *p && o.id != item.id)
            };
            if !known {
                out.push(PlanIssue::UnknownParent {
                    item: item.id.clone(),
                    parent: p.clone(),
                });
            }
        }
    }
    for u in &plan.units {
        if !plan.items.iter().any(|i| i.id == u.item) {
            out.push(PlanIssue::UnitWithoutItem(u.id.clone()));
        }
        for d in &u.deps {
            if !plan.units.iter().any(|o| o.id == *d) {
                out.push(PlanIssue::UnknownDependency {
                    unit: u.id.clone(),
                    dep: d.clone(),
                });
            }
        }
    }
    for u in &plan.units {
        match (&u.change, u.change_group) {
            (Some(c), _) if c.trim().is_empty() => out.push(PlanIssue::BlankChange(u.id.clone())),
            (None, Some(_)) => out.push(PlanIssue::ChangeGroupWithoutChange(u.id.clone())),
            _ => {}
        }
    }
    for u in &plan.units {
        let parents = plan.items.iter().find(|i| i.id == u.item).map(|i| &i.parent);
        for r in u
            .requirements
            .iter()
            .filter(|r| !parents.is_some_and(|p| p.contains(r)))
        {
            out.push(PlanIssue::UnitRequirementNotParent {
                unit: u.id.clone(),
                requirement: r.clone(),
            });
        }
    }
    cycles(plan, &mut out);
    out
}

/// Unit ids, each after its dependencies; ties keep file order; `None` on a cycle.
pub fn topological_order(plan: &PlanFile) -> Option<Vec<String>> {
    let adj = edges(plan);
    let mut left: Vec<usize> = adj.iter().map(Vec::len).collect();
    let mut users = vec![Vec::new(); adj.len()];
    for (i, deps) in adj.iter().enumerate() {
        for &d in deps {
            users[d].push(i);
        }
    }
    let mut ready: BinaryHeap<Reverse<usize>> = (0..adj.len()).filter(|&i| left[i] == 0).map(Reverse).collect();
    let mut order = Vec::new();
    while let Some(Reverse(n)) = ready.pop() {
        order.push(plan.units[n].id.clone());
        for &u in &users[n] {
            left[u] -= 1;
            if left[u] == 0 {
                ready.push(Reverse(u));
            }
        }
    }
    (order.len() == adj.len()).then_some(order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChangeGroup, CutKind, Item, Settings, Unit};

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
            size_limit: None,
            needs: None,
            kind: None,
            change: None,
            change_group: None,
            requirements: vec![],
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
    fn blank_change_and_group_without_change_are_refused() {
        let mut blank = unit("U-1", "P-1", &[]);
        blank.change = Some("  ".into());
        let mut grouped = unit("U-2", "P-1", &[]);
        grouped.change_group = Some(ChangeGroup::Added);
        let mut fine = unit("U-3", "P-1", &[]);
        fine.change = Some("Added x".into());
        fine.change_group = Some(ChangeGroup::Added);
        let got = check(vec![blank, grouped, fine]);
        assert_eq!(
            got,
            [
                PlanIssue::BlankChange("U-1".into()),
                PlanIssue::ChangeGroupWithoutChange("U-2".into())
            ]
        );
        assert!(got[0].to_string().contains("blank") && got[1].to_string().contains("without"));
    }

    #[test]
    fn unit_requirements_must_be_parents_of_its_item() {
        let mut ok = unit("U-1", "P-1", &[]);
        ok.requirements = vec!["R-001".into()];
        let mut bad = unit("U-2", "P-1", &[]);
        bad.requirements = vec!["R-002".into()];
        let want = PlanIssue::UnitRequirementNotParent {
            unit: "U-2".into(),
            requirement: "R-002".into(),
        };
        assert_eq!(check(vec![ok, bad]), std::slice::from_ref(&want));
        assert_eq!(want.to_string(), "U-2: requirement R-002 is not a parent of its item");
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
            PlanIssue::UnknownParent {
                item: "P-1".into(),
                parent: "P-1".into(),
            },
            PlanIssue::UnknownParent {
                item: "P-2".into(),
                parent: "P-9".into(),
            },
        ];
        assert_eq!(validate_plan(&bad, &[]), want);
    }

    #[test]
    fn listed_remark_and_version_parents_are_known() {
        let p = plan(vec![item("P-1", &["remark:7", "version:1.2.3"])], vec![]);
        let known = ["remark:7".to_string(), "version:1.2.3".to_string()];
        assert!(validate_plan(&p, &known).is_empty());
    }

    #[test]
    fn unlisted_remark_and_version_parents_are_unknown() {
        let p = plan(vec![item("P-1", &["remark:8", "version:9.0.0"])], vec![]);
        let known = ["remark:7".to_string(), "version:1.2.3".to_string()];
        let want = ["remark:8", "version:9.0.0"].map(|parent| PlanIssue::UnknownParent {
            item: "P-1".into(),
            parent: parent.into(),
        });
        assert_eq!(validate_plan(&p, &known), want);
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
            PlanIssue::UnknownParent {
                item: "P-1".into(),
                parent: "R-9".into(),
            },
            PlanIssue::UnitWithoutItem("U-1".into()),
            PlanIssue::UnknownDependency {
                unit: "U-1".into(),
                dep: "U-7".into(),
            },
        ];
        assert_eq!(got, want);
        assert_eq!(want[2].to_string(), "P-1: parent R-9 is unknown");
        assert_eq!(want[4].to_string(), "U-1: dependency U-7 is unknown");
    }

    #[test]
    fn two_unknown_parents_are_distinct() {
        let p = plan(vec![item("P-1", &["P-8", "P-9"])], vec![]);
        let got = validate_plan(&p, &[]);
        assert_eq!(got.len(), 2);
        assert_ne!(got[0].to_string(), got[1].to_string());
    }

    #[test]
    fn two_cycles_and_self_dependency() {
        let units = vec![
            unit("U-1", "P-1", &["U-2"]),
            unit("U-2", "P-1", &["U-1"]),
            unit("U-3", "P-1", &["U-3"]),
        ];
        let want = [
            PlanIssue::DependencyCycle("U-1".into()),
            PlanIssue::DependencyCycle("U-3".into()),
        ];
        assert_eq!(check(units), want);
    }

    #[test]
    fn cycle_behind_a_tail_is_reported_once() {
        let units = vec![
            unit("U-0", "P-1", &["U-1"]),
            unit("U-1", "P-1", &["U-2"]),
            unit("U-2", "P-1", &["U-3"]),
            unit("U-3", "P-1", &["U-1"]),
        ];
        assert_eq!(check(units), [PlanIssue::DependencyCycle("U-1".into())]);
    }

    #[test]
    fn every_issue_has_its_text() {
        let s = |x: &str| x.to_string();
        let cases = [
            (PlanIssue::DuplicateId(s("U-1")), "U-1: duplicate id"),
            (PlanIssue::ItemWithoutParent(s("P-1")), "P-1: item has no parent"),
            (
                PlanIssue::UnknownParent {
                    item: s("P-1"),
                    parent: s("R-9"),
                },
                "P-1: parent R-9 is unknown",
            ),
            (PlanIssue::UnitWithoutItem(s("U-1")), "U-1: unit item does not exist"),
            (
                PlanIssue::UnknownDependency {
                    unit: s("U-1"),
                    dep: s("U-7"),
                },
                "U-1: dependency U-7 is unknown",
            ),
            (PlanIssue::DependencyCycle(s("U-2")), "U-2: dependency cycle"),
        ];
        for (issue, text) in cases {
            assert_eq!(issue.to_string(), text);
        }
    }

    #[test]
    fn diamond_order_is_stable() {
        let units = vec![
            unit("U-4", "P-1", &["U-2", "U-3"]),
            unit("U-2", "P-1", &["U-1"]),
            unit("U-3", "P-1", &["U-1"]),
            unit("U-1", "P-1", &[]),
        ];
        let order = topological_order(&plan(vec![], units));
        assert_eq!(order, Some(["U-1", "U-2", "U-3", "U-4"].map(String::from).to_vec()));
        let cyc = vec![unit("U-1", "P-1", &["U-1"])];
        assert_eq!(topological_order(&plan(vec![], cyc)), None);
    }

    #[test]
    fn long_chain_does_not_overflow() {
        let units: Vec<Unit> = (0..1000)
            .map(|i| {
                let dep = format!("U-{}", i + 1);
                let deps: &[&str] = if i < 999 { &[dep.as_str()] } else { &[] };
                unit(&format!("U-{i}"), "P-1", deps)
            })
            .collect();
        assert!(check(units.clone()).is_empty());
        assert_eq!(topological_order(&plan(vec![], units)).map(|o| o.len()), Some(1000));
    }
}
