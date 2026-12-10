//! Duplicate plan items: the center marks one, and the program merges the two by the mark (R-032).

use crate::base::draft_in;
use crate::planrebuild::Events;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::PlanFile;
use serde_json::{Value, json};

const MARKED: &str = "plan_item_duplicate";

/// Why a duplicate mark was not recorded.
#[derive(Debug)]
pub enum DuplicateError {
    NotCenter(Role),
    UnknownItem(String),
    SameItem,
    /// The item to keep is itself marked as a duplicate.
    KeptIsDuplicate(String),
    ReasonRequired,
    Core(CoreError),
}

/// The data of the project's duplicate marks, in journal order.
fn marks<'a>(events: impl Events<'a>, project: &'a str) -> impl Iterator<Item = &'a Value> {
    let events = events.into_iter().map(Recorded::event);
    let own = events.filter(move |e| e.kind == MARKED && e.project == project);
    own.filter_map(|e| e.data.as_ref())
}

/// Records the center's mark that `item` is a duplicate of `of`; a refusal records nothing.
pub fn mark(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    item: &str,
    of: &str,
    who: Role,
    reason: &str,
) -> Result<(), DuplicateError> {
    if who != Role::Center {
        return Err(DuplicateError::NotCenter(who));
    }
    if let Some(id) = [item, of]
        .into_iter()
        .find(|id| !plan.items.iter().any(|i| i.id == *id))
    {
        return Err(DuplicateError::UnknownItem(id.to_string()));
    }
    if item == of {
        return Err(DuplicateError::SameItem);
    }
    if marks(core.events_after(0), project).any(|d| d["item"] == of) {
        return Err(DuplicateError::KeptIsDuplicate(of.to_string()));
    }
    if reason.trim().is_empty() {
        return Err(DuplicateError::ReasonRequired);
    }
    let data = json!({"item": item, "of": of, "reason": reason});
    let event = draft_in(project, MARKED, who, None, data);
    core.record(event).map(drop).map_err(DuplicateError::Core)
}

/// The plan with each marked item merged into the item it duplicates, in journal order.
pub fn merged<'a>(plan: &PlanFile, events: impl Events<'a>, project: &'a str) -> PlanFile {
    let mut view = plan.clone();
    for data in marks(events, project) {
        if let (Some(item), Some(of)) = (data["item"].as_str(), data["of"].as_str()) {
            merge(&mut view, item, of);
        }
    }
    view
}

/// Merges one pair; a pair that the plan does not hold changes nothing.
fn merge(plan: &mut PlanFile, item: &str, of: &str) {
    let at = |id: &str| plan.items.iter().position(|i| i.id == id);
    let (Some(from), Some(to)) = (at(item), at(of)) else {
        return;
    };
    if from == to {
        return;
    }
    let gone = plan.items[from].clone();
    plan.items[to].parent.extend(gone.parent);
    plan.items[to].view |= gone.view;
    plan.items.remove(from);
    for unit in plan.units.iter_mut().filter(|u| u.item == item) {
        unit.item = of.to_string();
    }
    for child in &mut plan.items {
        let mut parents: Vec<String> = Vec::new();
        for parent in std::mem::take(&mut child.parent) {
            let parent = if parent == item { of.to_string() } else { parent };
            if parent != child.id && !parents.contains(&parent) {
                parents.push(parent);
            }
        }
        child.parent = parents;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::record_plan_change;
    use crate::planintake::record;
    use crate::planview::view;
    use crate::testdir::TestDir;
    use kapel_plan::parse_plan;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = r#"
wave = 1
item = [
  { id = "P-1", title = "With", parent = ["R-1"], wave = 1 },
  { id = "P-2", title = "Without", wave = 1 },
  { id = "P-3", title = "Again", parent = ["R-2", "R-1", "P-1"], wave = 1, view = true },
  { id = "P-4", title = "Child", parent = ["P-3", "P-1"], wave = 1 },
]
unit = [{ id = "U-1", item = "P-3", title = "One", files = ["a.rs"], size = 10, what = "x" }]
"#;

    fn setup(name: &str) -> R<(TestDir, Core, PlanFile)> {
        let dir = TestDir::new("duplicate", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        Ok((dir, core, plan))
    }

    #[test]
    fn items_are_accepted_rejected_and_merged_with_three_records() -> R {
        let (_dir, mut core, plan) = setup("three")?;
        let known = ["R-1".to_string(), "R-2".to_string()];
        let parent = &known[..1];
        let added = record_plan_change(&mut core, "web", "added", "P-1", parent, Role::Center, "new", &[]);
        added.map_err(|e| format!("{e:?}"))?;
        mark(&mut core, "web", &plan, "P-3", "P-1", Role::Center, "same").map_err(|e| format!("{e:?}"))?;
        let seen = view(&plan, core.events_after(0), "web", &known);
        assert_eq!(record(&mut core, "web", &seen.rejects)?, 1);
        let kinds: Vec<&str> = core.events_after(1).iter().map(|r| r.event().kind.as_str()).collect();
        assert_eq!(kinds, ["plan_change", MARKED, "plan_item_rejected"]);
        let event = core.events_after(2)[0].event();
        let want = json!({"item": "P-3", "of": "P-1", "reason": "same"});
        assert_eq!((event.who.role, event.data.clone()), (Role::Center, Some(want)));
        let items = seen.plan.items.iter();
        let shape: Vec<String> = items
            .map(|i| format!("{}:{}:{}", i.id, i.parent.join(","), i.view))
            .collect();
        assert_eq!(shape, ["P-1:R-1,R-2:true", "P-4:P-1:false"]);
        assert_eq!(seen.plan.units[0].item, "P-1");
        assert_eq!(merged(&plan, core.events_after(0), "other"), plan);
        Ok(())
    }

    #[test]
    fn the_center_mark_is_recorded() -> R {
        let (_dir, mut core, plan) = setup("recorded")?;
        mark(&mut core, "web", &plan, "P-3", "P-1", Role::Center, "same").map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(1);
        assert_eq!(events.len(), 1);
        let event = events[0].event();
        assert_eq!((event.kind.as_str(), event.project.as_str()), (MARKED, "web"));
        let want = json!({"item": "P-3", "of": "P-1", "reason": "same"});
        assert_eq!((event.who.role, event.data.clone()), (Role::Center, Some(want)));
        Ok(())
    }

    #[test]
    fn an_executor_can_not_mark() -> R {
        let (_dir, mut core, plan) = setup("executor")?;
        let refused = mark(&mut core, "web", &plan, "P-3", "P-1", Role::Executor, "same");
        assert!(matches!(refused, Err(DuplicateError::NotCenter(Role::Executor))));
        assert!(core.events_after(1).is_empty());
        Ok(())
    }

    #[test]
    fn a_refused_mark_records_nothing() -> R {
        let (_dir, mut core, plan) = setup("refused")?;
        mark(&mut core, "web", &plan, "P-3", "P-1", Role::Center, "same").map_err(|e| format!("{e:?}"))?;
        let cases = [
            ("P-9", "P-1", "same", "UnknownItem(\"P-9\")"),
            ("P-2", "P-9", "same", "UnknownItem(\"P-9\")"),
            ("P-2", "P-2", "same", "SameItem"),
            ("P-2", "P-3", "same", "KeptIsDuplicate(\"P-3\")"),
            ("P-2", "P-1", "  ", "ReasonRequired"),
        ];
        for (item, of, reason, want) in cases {
            let refused = mark(&mut core, "web", &plan, item, of, Role::Center, reason);
            assert_eq!(refused.map_err(|e| format!("{e:?}")), Err(want.to_string()));
        }
        assert_eq!(core.events_after(1).len(), 1);
        Ok(())
    }
}
