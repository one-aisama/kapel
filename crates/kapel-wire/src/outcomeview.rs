//! What item outcomes change: titles, restored removed items, and the items held back from give-out (R-043, R-044).

use crate::planrebuild::Events;
use crate::planrebuild::last_entry_of;
use kapel_journal::Recorded;
use kapel_plan::{ItemOutcome, PlanFile};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The item, outcome and data of each readable outcome of the project, in journal order.
fn outcomes<'a>(events: impl Events<'a>, project: &'a str) -> impl Iterator<Item = (&'a str, ItemOutcome, &'a Value)> {
    let events = events.into_iter().map(Recorded::event);
    let own = events.filter(move |e| e.kind == "item_outcome" && e.project == project);
    own.filter_map(|e| {
        let data = e.data.as_ref()?;
        let outcome = ItemOutcome::deserialize(&data["outcome"]).ok()?;
        Some((data["item"].as_str()?, outcome, data))
    })
}

/// The items of the project whose latest outcome is defer or withdraw (R-043, R-044).
pub fn held<'a>(events: impl Events<'a>, project: &'a str) -> BTreeSet<String> {
    let latest: BTreeMap<&str, ItemOutcome> = outcomes(events, project).map(|(id, o, _)| (id, o)).collect();
    let stopped = latest
        .into_iter()
        .filter(|(_, o)| matches!(o, ItemOutcome::Defer | ItemOutcome::Withdraw));
    stopped.map(|(id, _)| id.to_string()).collect()
}

/// The plan with each overridden item of the project under its latest new title (units keep theirs), and
/// with every withdrawn, deferred or overridden item that it lacks restored with its units from the journal.
pub fn with_outcomes<'a>(plan: &PlanFile, events: impl Events<'a>, project: &'a str) -> PlanFile {
    let mut view = plan.clone();
    for (id, outcome, data) in outcomes(events.clone(), project) {
        if matches!(outcome, ItemOutcome::Continue | ItemOutcome::CutFiner) {
            continue;
        }
        if !view.items.iter().any(|i| i.id == id)
            && let Some((item, mut units)) = last_entry_of(events.clone(), project, id)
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
    use crate::giveout::GiveOutInputs;
    use crate::itemoutcome::{OutcomeAsk, record};
    use crate::pick::{LoopContext, give_out_ready, statuses};
    use crate::planjournal::record_plan_file;
    use crate::planview::view;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_metrics::settings::Settings;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::{MoveProof, UsageReading, parse_plan};
    use serde_json::json;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "First", parent = ["R-1"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "One", files = ["a.rs"], size = 50, check = "cargo test", what = "w" }]
"#;

    #[test]
    fn a_deferred_item_is_not_given_out_until_it_continues() -> R {
        let dir = TestDir::new("outcomeview", "defer")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        // U-2 belongs to another item and shares a file with the earlier U-1.
        let text = PLAN
            .replace("wave = 1 }]", "wave = 1 }, { id = \"P-2\", title = \"t\", parent = [\"R-1\"], wave = 1 }]")
            .replace(
                "what = \"w\" }]",
                "what = \"w\" }, { id = \"U-2\", item = \"P-2\", title = \"Two\", files = [\"a.rs\"], size = 50, check = \"cargo test\", what = \"w\" }]",
            );
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "p",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let outcome = |core: &mut Core, outcome| {
            let ask = OutcomeAsk {
                item: "P-1",
                outcome,
                reason: "why",
                new_title: None,
            };
            record(core, "p", &plan, &ask, Role::Center, "s-1").map_err(|e| format!("{e:?}"))
        };
        let give_out = |core: &mut Core| {
            let picked = give_out_ready(core, &ctx, UsageReading { percent: 10 });
            picked.map(|p| p.unit).map_err(|e| format!("{e:?}"))
        };
        outcome(&mut core, ItemOutcome::Defer)?;
        assert_eq!(give_out(&mut core)?.as_deref(), Some("U-2"));
        assert_eq!(statuses(&core, "p")["U-1"], UnitStatus::InList);
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        use UnitStatus::{AtGate, Done, InMergeQueue, Merged};
        for to in [AtGate, InMergeQueue, Merged, Done] {
            record_move_in(&mut core, "p", "U-2", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        assert_eq!(give_out(&mut core)?, None);
        outcome(&mut core, ItemOutcome::Continue)?;
        assert_eq!(give_out(&mut core)?.as_deref(), Some("U-1"));
        Ok(())
    }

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
