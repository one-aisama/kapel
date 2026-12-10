//! Tells units that turn a rule into a check from product units, so give-out takes them last (R-087).

use kapel_plan::PlanFile;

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
}
