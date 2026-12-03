//! Plan items from the owner's input, read back from the recorded plan changes (R-033, R-081, R-031).

use kapel_journal::Recorded;
use kapel_metrics::kind::PLAN_CHANGE;
use kapel_plan::{Item, PlanFile};
use serde_json::Value;

/// The item a plan change holds; `None` for a change without a title or with a bad field.
fn read_item(id: &str, data: &Value) -> Option<Item> {
    Some(Item {
        id: id.to_string(),
        title: data.get("title")?.as_str()?.to_string(),
        parent: serde_json::from_value(data.get("parent")?.clone()).ok()?,
        wave: u32::try_from(data.get("wave")?.as_u64()?).ok()?,
        unclear: false,
        view: data.get("view")?.as_bool()?,
    })
}

/// The plan with the project's recorded owner items that were not removed later appended.
pub fn with_items(plan: &PlanFile, events: &[Recorded], project: &str) -> PlanFile {
    let all = events.iter().map(Recorded::event);
    let ours = all.filter(|e| e.kind == PLAN_CHANGE && e.project == project);
    let mut added: Vec<Item> = Vec::new();
    for data in ours.filter_map(|e| e.data.as_ref()) {
        let Some(id) = data["item"].as_str() else {
            continue;
        };
        if data["change"] == "removed" {
            added.retain(|i| i.id != id);
        } else if data["change"] == "added" && !added.iter().any(|i| i.id == id) {
            added.extend(read_item(id, data));
        }
    }
    added.retain(|new| !plan.items.iter().any(|i| i.id == new.id));
    let mut view = plan.clone();
    view.items.extend(added);
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centerplan::with_cuts;
    use crate::plan::plan_change_event;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_plan::parse_plan;
    use serde_json::json;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// Records one plan change; a title brings the wave and view fields with it.
    fn change(core: &mut Core, project: &str, change: &str, id: &str, title: Option<&str>) -> R {
        let parent = ["version:0.1.0".to_string()];
        let mut event = plan_change_event(project, change, id, &parent, Role::Program);
        if let (Some(title), Some(data)) = (title, &mut event.data) {
            data["title"] = json!(title);
            data["wave"] = json!(3);
            data["view"] = json!(true);
        }
        core.record(event)?;
        Ok(())
    }

    #[test]
    fn added_owner_items_show_up_in_the_effective_plan_until_removed() -> R {
        let dir = TestDir::new("owneritems", "items")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let text = "wave=3\n[[item]]\nid='P'\ntitle='t'\nparent=['R-033']\nwave=1\n";
        let base = parse_plan(text).map_err(|e| format!("{e:?}"))?;
        change(&mut core, "kapel", "added", "fix", Some("broke"))?;
        change(&mut core, "kapel", "added", "gone", Some("dropped"))?;
        change(&mut core, "kapel", "added", "P", Some("again"))?;
        change(&mut core, "kapel", "added", "bare", None)?;
        change(&mut core, "other", "added", "theirs", Some("theirs"))?;
        change(&mut core, "kapel", "removed", "gone", None)?;
        let want = Item {
            id: "fix".to_string(),
            title: "broke".to_string(),
            parent: vec!["version:0.1.0".to_string()],
            wave: 3,
            unclear: false,
            view: true,
        };
        let view = with_cuts(&base, core.events_after(0), "kapel");
        assert_eq!(view.items, [base.items[0].clone(), want]);
        assert_eq!(with_items(&view, core.events_after(0), "kapel"), view, "applying twice");
        Ok(())
    }
}
