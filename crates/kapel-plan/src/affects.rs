//! What a change of a plan item or unit affects (R-031).

use crate::PlanFile;

/// For an item: its parents, then its unit ids. For a unit: its item, then the ids of the units
/// that depend on it. An unknown id gives an empty list.
pub fn affects(plan: &PlanFile, id: &str) -> Vec<String> {
    if let Some(item) = plan.items.iter().find(|i| i.id == id) {
        let units = plan.units.iter().filter(|u| u.item == id).map(|u| u.id.clone());
        return item.parent.iter().cloned().chain(units).collect();
    }
    if let Some(unit) = plan.units.iter().find(|u| u.id == id) {
        let users = plan.units.iter().filter(|u| u.deps.iter().any(|d| d == id));
        return std::iter::once(unit.item.clone())
            .chain(users.map(|u| u.id.clone()))
            .collect();
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_plan;

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-001", title = "First", parent = ["R-001", "R-002"], wave = 1 }]
unit = [
  { id = "U-001", item = "P-001", title = "One", files = [], size = 1, what = "one" },
  { id = "U-002", item = "P-001", title = "Two", deps = ["U-001"], files = [], size = 1, what = "two" },
  { id = "U-003", item = "P-001", title = "Three", deps = ["U-001"], files = [], size = 1, what = "three" },
]
"#;

    fn of(id: &str) -> Vec<String> {
        affects(&parse_plan(PLAN).unwrap_or_else(|e| panic!("{e:?}")), id)
    }

    #[test]
    fn item_affects_parents_and_units() {
        assert_eq!(of("P-001"), ["R-001", "R-002", "U-001", "U-002", "U-003"]);
    }

    #[test]
    fn unit_affects_item_and_dependents() {
        assert_eq!(of("U-001"), ["P-001", "U-002", "U-003"]);
    }

    #[test]
    fn unknown_id_affects_nothing() {
        assert!(of("U-999").is_empty());
    }
}
