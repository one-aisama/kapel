//! What a changed view of the owner affects, computed by the links of the plan (R-046).

use std::collections::{HashMap, HashSet};

use kapel_model::UnitStatus;
use kapel_plan::PlanFile;

/// What a changed view affects. Items and units are ids in plan file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Impact {
    /// The requirement numbers linked to the changed view.
    pub requirements: Vec<u16>,
    pub items: Vec<String>,
    /// Affected units: running, waits for an answer, at the gate, in merge queue.
    pub in_flight: Vec<String>,
    /// Affected units: merged, done.
    pub finished_code: Vec<String>,
    /// Affected units: in list, waits for a slot, stuck, rolled back.
    pub not_started: Vec<String>,
    /// In-flight units that are not affected: they go on.
    pub going_on: Vec<String>,
}

/// The ids of the items linked to the requirements, directly or through parent items.
fn affected_items<'a>(linked: &[u16], plan: &'a PlanFile) -> HashSet<&'a str> {
    let requirements: Vec<String> = linked.iter().map(|number| format!("R-{number:03}")).collect();
    let mut affected: HashSet<&str> = HashSet::new();
    // Every pass but the last adds an item, so a cycle of parents ends too.
    loop {
        let before = affected.len();
        for item in &plan.items {
            let mut parents = item.parent.iter();
            if parents.any(|parent| requirements.contains(parent) || affected.contains(parent.as_str())) {
                affected.insert(&item.id);
            }
        }
        if affected.len() == before {
            return affected;
        }
    }
}

/// Computes the impact; it only reads and interrupts no unit.
/// A unit absent from `statuses` counts as in list; a dropped unit is left out.
pub fn impact(linked: &[u16], plan: &PlanFile, statuses: &HashMap<String, UnitStatus>) -> Impact {
    use UnitStatus as S;

    let affected = affected_items(linked, plan);
    let items = plan.items.iter().filter(|item| affected.contains(item.id.as_str()));
    let mut result = Impact {
        requirements: linked.to_vec(),
        items: items.map(|item| item.id.clone()).collect(),
        ..Impact::default()
    };
    for unit in &plan.units {
        let hit = affected.contains(unit.item.as_str());
        let group = match statuses.get(&unit.id).copied().unwrap_or(S::InList) {
            S::Running | S::WaitsAnswer | S::AtGate | S::InMergeQueue if hit => &mut result.in_flight,
            S::Running | S::WaitsAnswer | S::AtGate | S::InMergeQueue => &mut result.going_on,
            S::Merged | S::Done if hit => &mut result.finished_code,
            S::InList | S::WaitsSlot | S::Stuck | S::RolledBack if hit => &mut result.not_started,
            S::Merged | S::Done | S::InList | S::WaitsSlot | S::Stuck | S::RolledBack | S::Dropped => continue,
        };
        group.push(unit.id.clone());
    }
    result
}

#[cfg(test)]
mod tests {
    use kapel_plan::{PlanError, parse_plan};

    use super::*;
    use UnitStatus as S;

    /// A plan of items (id, parent) and units (id, item), in the given order.
    fn plan(items: &[(&str, &str)], units: &[(&str, &str)]) -> Result<PlanFile, PlanError> {
        let mut text = String::from("wave = 1\n");
        for (id, parent) in items {
            text += &format!("[[item]]\nid = '{id}'\ntitle = 't'\nparent = ['{parent}']\nwave = 1\n");
        }
        for (id, item) in units {
            text += &format!("[[unit]]\nid = '{id}'\nitem = '{item}'\ntitle = 't'\n");
            text += "files = []\nsize = 1\nwhat = 'w'\n";
        }
        parse_plan(&text)
    }

    fn statuses(list: &[(&str, S)]) -> HashMap<String, S> {
        list.iter().map(|&(id, status)| (id.to_string(), status)).collect()
    }

    #[test]
    fn a_view_linked_to_two_of_five_running_units_names_them_and_the_rest_go_on() -> Result<(), PlanError> {
        let plan = plan(
            &[("P-1", "R-001"), ("P-2", "R-046"), ("P-3", "R-003")],
            &[
                ("U-1", "P-1"),
                ("U-2", "P-2"),
                ("U-3", "P-3"),
                ("U-4", "P-2"),
                ("U-5", "P-1"),
            ],
        )?;
        let running = ["U-1", "U-2", "U-3", "U-4", "U-5"].map(|id| (id, S::Running));
        let result = impact(&[46], &plan, &statuses(&running));
        assert_eq!(result.requirements, [46]);
        assert_eq!(result.items, ["P-2"]);
        assert_eq!(result.in_flight, ["U-2", "U-4"]);
        assert_eq!(result.going_on, ["U-1", "U-3", "U-5"]);
        assert!(result.finished_code.is_empty() && result.not_started.is_empty());
        Ok(())
    }

    #[test]
    fn every_status_falls_into_its_group() -> Result<(), PlanError> {
        let listed = [
            ("U-01", S::Running),
            ("U-02", S::WaitsAnswer),
            ("U-03", S::AtGate),
            ("U-04", S::InMergeQueue),
            ("U-05", S::Merged),
            ("U-06", S::Done),
            ("U-07", S::InList),
            ("U-08", S::WaitsSlot),
            ("U-09", S::Stuck),
            ("U-10", S::RolledBack),
            ("U-11", S::Dropped),
        ];
        let mut units: Vec<(&str, &str)> = listed.iter().map(|&(id, _)| (id, "P-1")).collect();
        // U-12 has no status; the units of the other item are not affected.
        units.push(("U-12", "P-1"));
        let others = listed.map(|(id, status)| (id.replace("U-", "X-"), status));
        units.extend(others.iter().map(|(id, _)| (id.as_str(), "P-2")));
        let plan = plan(&[("P-1", "R-002"), ("P-2", "R-003")], &units)?;
        let mut given = statuses(&listed);
        given.extend(others.iter().cloned());
        let result = impact(&[2], &plan, &given);
        assert_eq!(result.in_flight, ["U-01", "U-02", "U-03", "U-04"]);
        assert_eq!(result.finished_code, ["U-05", "U-06"]);
        assert_eq!(result.not_started, ["U-07", "U-08", "U-09", "U-10", "U-12"]);
        assert_eq!(result.going_on, ["X-01", "X-02", "X-03", "X-04"]);
        Ok(())
    }

    #[test]
    fn items_are_affected_transitively_in_plan_order_and_a_cycle_ends() -> Result<(), PlanError> {
        // P-3 stands before its parent; P-1 and P-4 form a cycle with no requirement.
        let plan = plan(
            &[
                ("P-3", "P-2"),
                ("P-1", "P-4"),
                ("P-2", "R-007"),
                ("P-4", "P-1"),
                ("P-5", "P-3"),
            ],
            &[("U-1", "P-5"), ("U-2", "P-1"), ("U-3", "P-3")],
        )?;
        let result = impact(&[7, 8], &plan, &HashMap::new());
        assert_eq!(result.requirements, [7, 8]);
        assert_eq!(result.items, ["P-3", "P-2", "P-5"]);
        assert_eq!(result.not_started, ["U-1", "U-3"]);
        Ok(())
    }
}
