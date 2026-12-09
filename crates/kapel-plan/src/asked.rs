//! The requirements a unit is asked for: its own list, else the parents of its plan item (R-149).

use crate::PlanFile;

/// The requirements a unit is asked for; `own` is true when the unit's own list gives them.
pub struct Asked<'a> {
    pub ids: &'a [String],
    pub own: bool,
}

/// The unit's own requirements, else the parents of its plan item; empty when the unit or its item is unknown.
pub fn asked_requirements<'a>(plan: &'a PlanFile, unit: &str) -> Asked<'a> {
    let unit = plan.units.iter().find(|u| u.id == unit);
    if let Some(own) = unit.map(|u| u.requirements.as_slice()).filter(|r| !r.is_empty()) {
        return Asked { ids: own, own: true };
    }
    let item = unit.map(|u| u.item.as_str());
    let ids = plan
        .items
        .iter()
        .find(|i| Some(i.id.as_str()) == item)
        .map_or(&[][..], |i| i.parent.as_slice());
    Asked { ids, own: false }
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
    { id = "U-002", item = "P-001", title = "Two", files = [], size = 1, what = "two", requirements = ["R-002"] },
]
"#;

    #[test]
    fn unit_is_asked_for_the_parents_of_its_item() {
        let plan = parse_plan(PLAN).unwrap_or_else(|e| panic!("{e:?}"));
        let asked = asked_requirements(&plan, "U-001");
        assert_eq!(
            (asked.ids, asked.own),
            (&["R-001".to_owned(), "R-002".to_owned()][..], false)
        );
        assert!(asked_requirements(&plan, "U-009").ids.is_empty());
        let own = asked_requirements(&plan, "U-002");
        assert_eq!((own.ids, own.own), (&["R-002".to_owned()][..], true));
    }
}
