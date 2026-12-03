//! Overridden items of the plan under their new titles, from the journalled outcomes (R-043, R-044).

use kapel_journal::Recorded;
use kapel_plan::{ItemOutcome, PlanFile};
use serde::Deserialize;

/// The plan with each overridden item of the project under its latest new title; units keep theirs.
pub fn with_outcomes(plan: &PlanFile, events: &[Recorded], project: &str) -> PlanFile {
    let mut view = plan.clone();
    let events = events.iter().map(Recorded::event);
    for event in events.filter(|e| e.kind == "item_outcome" && e.project == project) {
        let Some(data) = event.data.as_ref() else {
            continue;
        };
        let outcome = ItemOutcome::deserialize(&data["outcome"]);
        if !matches!(outcome, Ok(ItemOutcome::Override)) {
            continue;
        }
        if let (Some(id), Some(title)) = (data["item"].as_str(), data["title"].as_str()) {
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
    use crate::itemoutcome::{OutcomeAsk, record};
    use crate::planview::view;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_plan::parse_plan;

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
}
