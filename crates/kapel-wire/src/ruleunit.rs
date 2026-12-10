//! Tells units that turn a rule into a check from product units, so give-out takes them last (R-087).

use kapel_model::UnitStatus;
use kapel_plan::PlanFile;
use std::collections::HashMap;

/// True for the ids of the items that R-087 makes: a rule to a check.
pub fn is_rule_item(id: &str) -> bool {
    ["RULE-", "old-rule-", "GUARD-"].iter().any(|p| id.starts_with(p))
}

/// True when the item of `unit` is a rule item.
pub fn is_rule_unit(plan: &PlanFile, unit: &str) -> bool {
    plan.units.iter().any(|u| u.id == unit && is_rule_item(&u.item))
}

/// The ready rule units that must wait: all of them while a ready product unit of the current wave or earlier exists.
pub fn waits_for_product<'a>(plan: &PlanFile, ready: &[&'a str]) -> Vec<&'a str> {
    let current = |id: &str| {
        let item = plan.units.iter().find(|u| u.id == id).map(|u| &u.item);
        item.is_some_and(|i| plan.items.iter().any(|x| &x.id == i && x.wave <= plan.wave))
    };
    if !ready.iter().any(|id| !is_rule_unit(plan, id) && current(id)) {
        return Vec::new();
    }
    ready.iter().copied().filter(|id| is_rule_unit(plan, id)).collect()
}

/// The ready rule units that must wait for a unit of their own item: a sibling is running, at the gate, in the merge queue or merged,
/// or an earlier ready unit of the item goes on first. Product units are never returned (R-087).
pub fn one_per_item<'a>(plan: &PlanFile, ready: &[&'a str], statuses: &HashMap<String, UnitStatus>) -> Vec<&'a str> {
    let item_of = |id: &str| plan.units.iter().find(|u| u.id == id).map(|u| u.item.as_str());
    let active = |s: Option<&UnitStatus>| {
        s.is_some_and(|s| {
            matches!(
                s,
                UnitStatus::Running | UnitStatus::AtGate | UnitStatus::InMergeQueue | UnitStatus::Merged
            )
        })
    };
    let mut first: Vec<&str> = Vec::new();
    let mut waiting = Vec::new();
    for &id in ready.iter().filter(|id| is_rule_unit(plan, id)) {
        let item = item_of(id);
        let busy = plan
            .units
            .iter()
            .any(|u| Some(u.item.as_str()) == item && u.id != id && active(statuses.get(&u.id)));
        if busy || item.is_some_and(|i| first.contains(&i)) {
            waiting.push(id);
        } else if let Some(i) = item {
            first.push(i);
        }
    }
    waiting
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_plan::parse_plan;

    fn plan() -> PlanFile {
        let unit = |id: &str, item: &str| {
            format!(
                "[[unit]]\nid = \"{id}\"\nitem = \"{item}\"\ntitle = \"t\"\nfiles = [\"a.rs\"]\nsize = 5\nwhat = \"w\"\n"
            )
        };
        let head = "wave = 1\nitem = [{ id = \"RULE-1\", title = \"t\", wave = 1 }, { id = \"old-rule-3\", title = \"t\", wave = 1 }, \
            { id = \"GUARD-2\", title = \"t\", wave = 1 }, { id = \"P-1\", title = \"t\", wave = 1 }, { id = \"P-2\", title = \"t\", wave = 2 }]\n";
        let units = [
            ("U-1", "RULE-1"),
            ("U-2", "old-rule-3"),
            ("U-3", "GUARD-2"),
            ("U-4", "P-1"),
            ("U-5", "P-2"),
            ("U-6", "RULE-1"),
            ("U-7", "P-1"),
        ];
        let body: String = units.iter().map(|(u, i)| unit(u, i)).collect();
        parse_plan(&[head, &body].concat()).unwrap()
    }

    #[test]
    fn rule_items_are_told_by_their_prefix() {
        assert!(["RULE-1", "old-rule-3", "GUARD-2"].iter().all(|id| is_rule_item(id)));
        assert!(!is_rule_item("P-1"));
        assert!(is_rule_unit(&plan(), "U-2"));
        assert!(!is_rule_unit(&plan(), "U-4"));
    }

    #[test]
    fn a_ready_product_unit_of_the_current_wave_holds_every_rule_unit() {
        let ready = ["U-1", "U-2", "U-3", "U-4"];
        assert_eq!(waits_for_product(&plan(), &ready), ["U-1", "U-2", "U-3"]);
    }

    #[test]
    fn without_a_current_ready_product_unit_nothing_waits() {
        assert!(waits_for_product(&plan(), &["U-1", "U-2", "U-3"]).is_empty());
        assert!(waits_for_product(&plan(), &["U-1", "U-5"]).is_empty());
    }

    #[test]
    fn a_rule_unit_waits_while_a_sibling_runs_and_goes_on_when_it_is_done_or_dropped() {
        let status = |s| HashMap::from([("U-1".to_string(), s)]);
        assert_eq!(one_per_item(&plan(), &["U-6"], &status(UnitStatus::Running)), ["U-6"]);
        assert!(one_per_item(&plan(), &["U-6"], &status(UnitStatus::Done)).is_empty());
        assert!(one_per_item(&plan(), &["U-6"], &status(UnitStatus::Dropped)).is_empty());
    }

    #[test]
    fn a_rolled_back_stuck_or_waiting_sibling_does_not_hold_the_rule_unit() {
        let status = |s| HashMap::from([("U-1".to_string(), s)]);
        for s in [UnitStatus::RolledBack, UnitStatus::Stuck, UnitStatus::WaitsAnswer] {
            assert!(one_per_item(&plan(), &["U-6"], &status(s)).is_empty());
        }
    }

    #[test]
    fn a_running_gated_queued_or_merged_sibling_holds_the_rule_unit() {
        let status = |s| HashMap::from([("U-1".to_string(), s)]);
        for s in [
            UnitStatus::Running,
            UnitStatus::AtGate,
            UnitStatus::InMergeQueue,
            UnitStatus::Merged,
        ] {
            assert_eq!(one_per_item(&plan(), &["U-6"], &status(s)), ["U-6"]);
        }
    }

    #[test]
    fn of_two_ready_units_of_one_rule_item_only_the_first_goes_on() {
        let mut statuses = HashMap::new();
        assert_eq!(one_per_item(&plan(), &["U-1", "U-6"], &statuses), ["U-6"]);
        statuses.insert("U-1".to_string(), UnitStatus::Done);
        assert!(one_per_item(&plan(), &["U-6"], &statuses).is_empty());
    }

    #[test]
    fn different_rule_items_and_product_units_do_not_hold_each_other() {
        let statuses = HashMap::from([("U-4".to_string(), UnitStatus::Running)]);
        assert!(one_per_item(&plan(), &["U-1", "U-2", "U-3"], &statuses).is_empty());
        assert!(one_per_item(&plan(), &["U-4", "U-7"], &statuses).is_empty());
    }
}
