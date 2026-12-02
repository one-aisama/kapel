//! Whether a plan is detailed for the near wave only and in outline beyond it (R-034).

use kapel_plan::{Item, PlanFile, Unit};

/// One finding of `inspect_outline`; every variant carries the ids involved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutlineFinding {
    LaterItemHasUnits { item: String, units: Vec<String> },
    NoCheck { item: String, unit: String },
    UnknownDependency { item: String, unit: String, dep: String },
    NoRequirement { item: String, unit: String },
}

fn near_unit(plan: &PlanFile, item: &Item, unit: &Unit, out: &mut Vec<OutlineFinding>) {
    let ids = || (item.id.clone(), unit.id.clone());
    if unit.check.trim().is_empty() {
        let (item, unit) = ids();
        out.push(OutlineFinding::NoCheck { item, unit });
    }
    for dep in &unit.deps {
        if !plan.units.iter().any(|known| &known.id == dep) {
            let (item, unit) = ids();
            let dep = dep.clone();
            out.push(OutlineFinding::UnknownDependency { item, unit, dep });
        }
    }
    if !item.parent.iter().any(|parent| parent.starts_with("R-")) {
        let (item, unit) = ids();
        out.push(OutlineFinding::NoRequirement { item, unit });
    }
}

/// Findings of the near wave (`plan.wave`) and of later waves; earlier waves are not inspected.
pub fn inspect_outline(plan: &PlanFile) -> Vec<OutlineFinding> {
    let mut out = Vec::new();
    for item in plan.items.iter().filter(|item| item.wave >= plan.wave) {
        let units = plan.units.iter().filter(|unit| unit.item == item.id);
        if item.wave == plan.wave {
            for unit in units {
                near_unit(plan, item, unit, &mut out);
            }
            continue;
        }
        let units: Vec<String> = units.map(|unit| unit.id.clone()).collect();
        if !units.is_empty() {
            let item = item.id.clone();
            out.push(OutlineFinding::LaterItemHasUnits { item, units });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use kapel_plan::{PlanError, parse_plan};

    use super::*;

    // P-1 is earlier, P-2 and P-3 are near (P-3 has no units yet), P-4 is later.
    const CLEAN: &str = r#"
wave = 2
item = [
  { id = "P-1", title = "Earlier", wave = 1 },
  { id = "P-2", title = "Near", parent = ["P-1", "R-034"], wave = 2 },
  { id = "P-3", title = "Near, not cut", wave = 2 },
  { id = "P-4", title = "Later", wave = 3 },
]
unit = [
  { id = "U-1", item = "P-1", title = "a", deps = ["U-9"], files = [], size = 10, what = "a" },
  { id = "U-2", item = "P-2", title = "b", files = [], size = 10, check = "tests", what = "b" },
  { id = "U-3", item = "P-2", title = "c", deps = ["U-1", "U-2"], files = [], size = 10, check = "run", what = "c" },
]
"#;

    fn inspected(from: &str, to: &str) -> Result<Vec<OutlineFinding>, PlanError> {
        assert!(CLEAN.contains(from), "{from}");
        Ok(inspect_outline(&parse_plan(&CLEAN.replace(from, to))?))
    }

    #[test]
    fn a_clean_sample_has_no_findings() -> Result<(), PlanError> {
        assert_eq!(inspect_outline(&parse_plan(CLEAN)?), []);
        Ok(())
    }

    #[test]
    fn a_later_item_with_units_is_found() -> Result<(), PlanError> {
        let want = OutlineFinding::LaterItemHasUnits {
            item: "P-4".into(),
            units: vec!["U-2".into(), "U-3".into()],
        };
        let later = inspected(r#"item = "P-2""#, r#"item = "P-4""#)?;
        assert_eq!(later, [want]);
        Ok(())
    }

    #[test]
    fn an_empty_or_blank_check_is_found() -> Result<(), PlanError> {
        let want = OutlineFinding::NoCheck {
            item: "P-2".into(),
            unit: "U-2".into(),
        };
        for check in ["", r#"check = "", "#, r#"check = " ", "#] {
            let found = inspected(r#"check = "tests", "#, check)?;
            assert_eq!(found, std::slice::from_ref(&want), "{check:?}");
        }
        Ok(())
    }

    #[test]
    fn a_dependency_on_no_unit_is_found() -> Result<(), PlanError> {
        let want = OutlineFinding::UnknownDependency {
            item: "P-2".into(),
            unit: "U-3".into(),
            dep: "P-1".into(),
        };
        assert_eq!(inspected(r#"["U-1", "U-2"]"#, r#"["U-1", "P-1"]"#)?, [want]);
        Ok(())
    }

    #[test]
    fn each_unit_of_an_item_without_a_requirement_is_found() -> Result<(), PlanError> {
        let want = ["U-2", "U-3"].map(|unit| OutlineFinding::NoRequirement {
            item: "P-2".into(),
            unit: unit.into(),
        });
        for parent in ["[]", r#"["P-1", "remark:R-034"]"#] {
            assert_eq!(inspected(r#"["P-1", "R-034"]"#, parent)?, want, "{parent}");
        }
        Ok(())
    }
}
