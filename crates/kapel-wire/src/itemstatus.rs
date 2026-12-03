//! Statuses of plan items, computed from their outcomes and the statuses of their units (R-040).

use crate::centerplan::with_cuts;
use kapel_journal::{Recorded, State};
use kapel_model::{ItemStatus, UnitStatus};
use kapel_plan::{ItemOutcome, PlanFile};
use serde::Deserialize;

/// The status of every item of the plan, with the center's cuts applied, in plan order.
pub fn of(plan: &PlanFile, events: &[Recorded], project: &str) -> Vec<(String, ItemStatus)> {
    // In the view a cut unit is replaced by its parts, so its drop does not count for the item.
    let view = with_cuts(plan, events, project);
    let state = State::from_events(events);
    let status = |item: &str| {
        if let Some(set) = set_by_outcome(events, project, item) {
            return set;
        }
        let own = view.units.iter().filter(|u| u.item == item);
        let units: Vec<Option<UnitStatus>> = own.map(|u| state.status_in(project, &u.id)).collect();
        from_units(&units)
    };
    view.items.iter().map(|i| (i.id.clone(), status(&i.id))).collect()
}

fn from_units(units: &[Option<UnitStatus>]) -> ItemStatus {
    use UnitStatus::{Done, Dropped, InList, WaitsSlot};
    if units.is_empty() {
        return ItemStatus::Coarse;
    }
    let finished = units.iter().all(|s| matches!(s, Some(Done | Dropped)));
    if finished && units.contains(&Some(Done)) {
        ItemStatus::Done
    } else if units.iter().all(|s| *s == Some(Dropped)) {
        ItemStatus::Dropped
    } else if units.iter().flatten().any(|s| !matches!(s, InList | WaitsSlot)) {
        ItemStatus::InProgress
    } else {
        ItemStatus::Detailed
    }
}

/// The status the latest withdraw or defer holds the item in, unless a later continue or cut_finer lifted it.
fn set_by_outcome(events: &[Recorded], project: &str, item: &str) -> Option<ItemStatus> {
    let newest_first = events.iter().rev().map(Recorded::event);
    let own = newest_first.filter(|e| e.kind == "item_outcome" && e.project == project);
    let mut outcomes = own.filter_map(|e| {
        let data = e.data.as_ref().filter(|d| d["item"] == item)?;
        ItemOutcome::deserialize(data.get("outcome")?).ok()
    });
    // An override says nothing about the status, so it neither sets nor lifts one.
    match outcomes.find(|o| *o != ItemOutcome::Override)? {
        ItemOutcome::Withdraw => Some(ItemStatus::Dropped),
        ItemOutcome::Defer => Some(ItemStatus::Postponed),
        ItemOutcome::Continue | ItemOutcome::CutFiner | ItemOutcome::Override => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use ItemStatus::{Coarse, Detailed, Done, Dropped, InProgress, Postponed};
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_plan::parse_plan;
    use serde_json::{Value, json};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// A journal and a plan whose item P has units A and B and whose item Q has none.
    fn setup(name: &str) -> R<(TestDir, Core, PlanFile)> {
        let dir = TestDir::new("itemstatus", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        let unit = |id| format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
        let items = "wave=1\nitem=[{id='P',title='t',wave=1},{id='Q',title='t',wave=1}]\n";
        let text = format!("{items}{}{}", unit("A"), unit("B"));
        Ok((dir, core, parse_plan(&text).map_err(|e| format!("{e:?}"))?))
    }

    fn put(core: &mut Core, kind: &str, unit: &str, data: Value) -> R {
        core.record(draft_in("p", kind, Role::Program, Some(unit), data))?;
        Ok(())
    }

    fn unit_is(core: &mut Core, unit: &str, status: UnitStatus) -> R {
        put(core, "status", unit, json!({"status": status}))
    }

    fn first(core: &Core, plan: &PlanFile) -> Option<ItemStatus> {
        of(plan, core.events_after(0), "p").first().map(|(_, s)| *s)
    }

    #[test]
    fn units_give_coarse_detailed_in_progress_done_and_dropped() -> R {
        let (_dir, mut core, plan) = setup("units")?;
        let none = of(&plan, &[], "p");
        assert_eq!(none, [("P".to_string(), Detailed), ("Q".to_string(), Coarse)]);
        use UnitStatus as U;
        let steps = [
            ("A", U::InList, Detailed),
            ("B", U::WaitsSlot, Detailed),
            ("A", U::Running, InProgress),
            // Never done while one unit is open.
            ("A", U::Done, InProgress),
            ("B", U::Merged, InProgress),
            ("B", U::Done, Done),
            ("B", U::Dropped, Done),
            ("A", U::Dropped, Dropped),
        ];
        for (unit, to, item) in steps {
            unit_is(&mut core, unit, to)?;
            assert_eq!(first(&core, &plan), Some(item), "{unit} {to:?}");
        }
        Ok(())
    }

    #[test]
    fn a_unit_replaced_by_a_cut_does_not_drop_the_item() -> R {
        let (_dir, mut core, plan) = setup("cut")?;
        let part = json!({"title": "t", "what": "w", "files": [], "size": 1, "check": "c"});
        let data = json!({"outcome": "cut", "ids": ["A-1"], "parts": [part]});
        put(&mut core, "center_decision", "A", data)?;
        unit_is(&mut core, "A", UnitStatus::Dropped)?;
        unit_is(&mut core, "B", UnitStatus::Dropped)?;
        // The dropped B is a status of its own; the part A-1 keeps the item from being dropped.
        assert_eq!(first(&core, &plan), Some(InProgress));
        Ok(())
    }

    #[test]
    fn outcomes_withdraw_and_defer_until_a_later_one_lifts_them() -> R {
        let (_dir, mut core, plan) = setup("outcomes")?;
        unit_is(&mut core, "A", UnitStatus::Running)?;
        let steps = [
            ("P", "override", InProgress),
            ("P", "defer", Postponed),
            ("P", "override", Postponed),
            ("Q", "continue", Postponed),
            ("P", "continue", InProgress),
            ("P", "withdraw", Dropped),
            ("P", "override", Dropped),
            ("P", "cut_finer", InProgress),
        ];
        for (item, outcome, want) in steps {
            let data = json!({"item": item, "outcome": outcome});
            core.record(draft_in("p", "item_outcome", Role::Center, None, data))?;
            assert_eq!(first(&core, &plan), Some(want), "{item} {outcome}");
        }
        // An outcome decides for an item without units too, and only in its own project.
        let data = json!({"item": "Q", "outcome": "defer"});
        core.record(draft_in("other", "item_outcome", Role::Center, None, data.clone()))?;
        let last = |core: &Core| of(&plan, core.events_after(0), "p").pop().map(|(_, s)| s);
        assert_eq!(last(&core), Some(Coarse));
        core.record(draft_in("p", "item_outcome", Role::Center, None, data))?;
        assert_eq!(last(&core), Some(Postponed));
        Ok(())
    }
}
