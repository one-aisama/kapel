//! The plan with overridden titles and the removed items that have an outcome restored (R-043, R-044).

use crate::planrebuild::last_entry_of;
use kapel_journal::Recorded;
use kapel_plan::{ItemOutcome, PlanFile};
use serde::Deserialize;

/// The plan with each overridden item of the project under its latest new title (units keep theirs), and
/// with every withdrawn, deferred or overridden item that it lacks restored with its units from the journal.
pub fn with_outcomes(plan: &PlanFile, events: &[Recorded], project: &str) -> PlanFile {
    let mut view = plan.clone();
    let own = events.iter().map(Recorded::event);
    for event in own.filter(|e| e.kind == "item_outcome" && e.project == project) {
        let Some(data) = event.data.as_ref() else {
            continue;
        };
        let outcome = ItemOutcome::deserialize(&data["outcome"]);
        let Ok(outcome @ (ItemOutcome::Withdraw | ItemOutcome::Defer | ItemOutcome::Override)) = outcome else {
            continue;
        };
        let Some(id) = data["item"].as_str() else {
            continue;
        };
        if !view.items.iter().any(|i| i.id == id)
            && let Some((item, mut units)) = last_entry_of(events, project, id)
        {
            units.retain(|u| !view.units.iter().any(|held| held.id == u.id));
            view.items.push(item);
            view.units.append(&mut units);
        }
        if outcome == ItemOutcome::Override
            && let Some(title) = data["title"].as_str()
        {
            for item in view.items.iter_mut().filter(|i| i.id == id) {
                item.title = title.to_string();
            }
        }
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::itemoutcome::{OutcomeAsk, record};
    use crate::planjournal::record_plan_file;
    use crate::planview::view;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_plan::parse_plan;
    use serde_json::json;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "First", parent = ["R-1"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "One", files = ["a.rs"], size = 50, check = "c", what = "w" }]
"#;

    #[test]
    fn an_override_shows_the_latest_title_and_another_project_is_untouched() -> R {
        let dir = TestDir::new("outcomeview", "override")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        for title in ["Newer", "Newest"] {
            let ask = OutcomeAsk {
                item: "P-1",
                outcome: ItemOutcome::Override,
                reason: "why",
                new_title: Some(title),
            };
            record(&mut core, "p", &plan, &ask, Role::Center, "s-1").map_err(|e| format!("{e:?}"))?;
        }
        let events = core.events_after(0);
        let seen = view(&plan, events, "p", &["R-1".to_string()]).plan;
        assert_eq!(seen.items[0].title, "Newest");
        assert_eq!(seen.units, plan.units);
        assert_eq!(with_outcomes(&plan, events, "other"), plan);
        Ok(())
    }

    #[test]
    fn a_withdrawn_item_removed_from_the_file_stays_in_the_view_with_its_cuts() -> R {
        let dir = TestDir::new("outcomeview", "withdraw")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        record_plan_file(&mut core, "p", &plan)?;
        let ask = OutcomeAsk {
            item: "P-1",
            outcome: ItemOutcome::Withdraw,
            reason: "why",
            new_title: None,
        };
        record(&mut core, "p", &plan, &ask, Role::Center, "s-1").map_err(|e| format!("{e:?}"))?;
        let file = parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        record_plan_file(&mut core, "p", &file)?;
        let requirements = ["R-1".to_string()];
        let seen = view(&file, core.events_after(0), "p", &requirements).plan;
        assert_eq!((&seen.items, &seen.units), (&plan.items, &plan.units));
        assert_eq!(with_outcomes(&file, core.events_after(0), "other"), file);
        let part = json!({"title": "t", "what": "w", "files": ["a.rs"], "size": 5, "check": "c"});
        // A composed unit that is cut afterwards must not be composed again.
        for (outcome, subject, ids) in [
            ("cut", "U-1", vec!["U-2", "U-3"]),
            ("compose", "P-1", vec!["U-4"]),
            ("cut", "U-4", vec!["U-5", "U-6"]),
        ] {
            let data = json!({"outcome": outcome, "ids": ids, "parts": vec![&part; ids.len()]});
            core.record(draft_in("p", "center_decision", Role::Center, Some(subject), data))?;
        }
        let seen = view(&file, core.events_after(0), "p", &requirements).plan;
        let ids: Vec<&str> = seen.units.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(ids, ["U-2", "U-3", "U-5", "U-6"]);
        Ok(())
    }
}
