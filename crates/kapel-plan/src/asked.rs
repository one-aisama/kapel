//! The requirements a unit is asked for: the parents of its plan item (R-149).

use crate::PlanFile;

/// The parents of the unit's plan item; empty when the unit or its item is unknown.
pub fn asked_requirements<'a>(plan: &'a PlanFile, unit: &str) -> &'a [String] {
    let item = plan.units.iter().find(|u| u.id == unit).map(|u| u.item.as_str());
    plan.items
        .iter()
        .find(|i| Some(i.id.as_str()) == item)
        .map_or(&[], |i| i.parent.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_plan;

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-001", title = "First", parent = ["R-001", "R-002"], wave = 1 }]
unit = [{ id = "U-001", item = "P-001", title = "One", files = [], size = 1, what = "one" }]
"#;

    #[test]
    fn unit_is_asked_for_the_parents_of_its_item() {
        let plan = parse_plan(PLAN).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(asked_requirements(&plan, "U-001"), ["R-001", "R-002"]);
        assert!(asked_requirements(&plan, "U-009").is_empty());
    }
}
