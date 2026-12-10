//! Plan items the program adds from the owner's input, recorded as plan changes and read back (R-033, R-081, R-031).

use crate::plan::plan_change_event;
use crate::planrebuild::Events;
use crate::versions::{VersionsError, channels_from_journal};
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_metrics::kind::PLAN_CHANGE;
use kapel_model::Role;
use kapel_plan::{Item, PlanFile};
use kapel_reqs::remark::{Parent, Placing, Refusal, Remark, place_item};
use serde_json::{Value, json};
use std::fmt;

/// What the owner's input gives for a new plan item; `base` is the id wanted for it.
#[derive(Debug, Clone, Copy)]
pub struct OwnerItem<'a> {
    pub base: &'a str,
    pub title: &'a str,
    pub view: bool,
    pub parent: Parent<'a>,
    pub remarks: &'a [Remark],
}

/// Why the item was not recorded.
#[derive(Debug)]
pub enum OwnerItemError {
    Versions(VersionsError),
    Refused(Refusal),
    Core(CoreError),
}

impl fmt::Display for OwnerItemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let why = match self {
            Self::Versions(e) => return e.fmt(f),
            Self::Core(e) => return e.fmt(f),
            Self::Refused(Refusal::UnknownRemark) => "there is no such remark",
            Self::Refused(Refusal::UnknownVersion) => "there is no such version",
            Self::Refused(Refusal::NotCenter) => "only the center places a plan item",
            Self::Refused(Refusal::EmptyId) => "the plan item has no valid id",
            Self::Refused(Refusal::EmptyTitle) => "the plan item has no title",
            Self::Refused(Refusal::RemarkItem) => "a plan item made from a remark cannot be discarded",
        };
        f.write_str(why)
    }
}

impl From<CoreError> for OwnerItemError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

fn changes<'a>(events: impl Events<'a>, project: &'a str) -> impl Iterator<Item = &'a Value> {
    let all = events.into_iter().map(Recorded::event);
    let ours = all.filter(move |e| e.kind == PLAN_CHANGE && e.project == project);
    ours.filter_map(|e| e.data.as_ref())
}

/// The first of `base`, `base-2`, ... that neither the plan file nor an earlier added change has.
fn free_id(plan: &PlanFile, events: &[Recorded], project: &str, base: &str) -> String {
    let taken = |id: &str| {
        plan.items.iter().any(|i| i.id == id)
            || changes(events, project).any(|d| d["change"] == "added" && d["item"] == id)
    };
    let mut id = base.to_string();
    for n in 2.. {
        if !taken(&id) {
            break;
        }
        id = format!("{base}-{n}");
    }
    id
}

/// Places the item as the center does, in the wave of the plan, and records it as one added plan change
/// by `who`; a refusal records nothing.
pub fn record_owner_item(
    core: &mut Core,
    plan: &PlanFile,
    project: &str,
    new: OwnerItem<'_>,
    who: Role,
) -> Result<Item, OwnerItemError> {
    let events = core.events_after(0);
    let channels = channels_from_journal(events, project).map_err(OwnerItemError::Versions)?;
    let id = free_id(plan, events, project, new.base);
    let placing = Placing {
        id: &id,
        title: new.title,
        wave: plan.wave,
        view: new.view,
        parent: new.parent,
    };
    let item = place_item(Role::Center, placing, new.remarks, &channels).map_err(OwnerItemError::Refused)?;
    let mut event = plan_change_event(project, "added", &item.id, &item.parent, who);
    if let Some(data) = &mut event.data {
        data["title"] = json!(item.title);
        data["wave"] = json!(item.wave);
        data["view"] = json!(item.view);
    }
    core.record(event)?;
    Ok(item)
}

/// The item a plan change holds: the top-level fields, or the `entry` of the program's own items when the
/// change has no title; `None` for a change with a bad field.
fn read_item(id: &str, data: &Value) -> Option<Item> {
    let top = data.get("title").is_some();
    let src = if top { data } else { data.get("entry")? };
    let view = match src.get("view") {
        Some(v) => v.as_bool()?,
        None if top => return None,
        None => false,
    };
    Some(Item {
        id: id.to_string(),
        title: src.get("title")?.as_str()?.to_string(),
        parent: serde_json::from_value(src.get("parent").or_else(|| data.get("parent"))?.clone()).ok()?,
        wave: u32::try_from(src.get("wave")?.as_u64()?).ok()?,
        unclear: false,
        view,
    })
}

/// The plan with the project's recorded owner items that were not removed later appended.
pub fn with_items<'a>(plan: &PlanFile, events: impl Events<'a>, project: &'a str) -> PlanFile {
    let mut added: Vec<Item> = Vec::new();
    for data in changes(events, project) {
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
    use crate::planjournal::record_item_added;
    use crate::testdir::TestDir;
    use crate::versions::publish_version;
    use kapel_merge::version::Version;
    use kapel_plan::parse_plan;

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

    fn plan() -> R<PlanFile> {
        let text = "wave=3\n[[item]]\nid='fix'\ntitle='t'\nparent=['R-033']\nwave=1\n";
        parse_plan(text).map_err(|e| format!("{e:?}").into())
    }

    fn add(core: &mut Core, project: &str, version: Version) -> R<Item> {
        let new = OwnerItem {
            base: "fix",
            title: "broke",
            view: true,
            parent: Parent::Version(version),
            remarks: &[],
        };
        record_owner_item(core, &plan()?, project, new, Role::Program).map_err(|e| format!("{e:?}").into())
    }

    #[test]
    fn a_recorded_item_shows_up_with_a_free_id_taken_in_its_project_only() -> R {
        let dir = TestDir::new("owneritems", "recorded")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let ours = publish_version(&mut core, "kapel", "aaa", &[])?;
        let theirs = publish_version(&mut core, "other", "bbb", &[])?;
        add(&mut core, "other", theirs)?;
        let first = add(&mut core, "kapel", ours)?;
        let second = add(&mut core, "kapel", ours)?;
        assert_eq!((first.id.as_str(), second.id.as_str()), ("fix-2", "fix-3"));
        let want = Item {
            id: "fix-2".to_string(),
            title: "broke".to_string(),
            parent: vec!["version:0.1.0".to_string()],
            wave: 3,
            unclear: false,
            view: true,
        };
        assert_eq!(first, want);
        let author = core.events_after(0).last().map(|r| r.event().who.role);
        assert_eq!(author, Some(Role::Program));
        let base = plan()?;
        let view = with_cuts(&base, core.events_after(0), "kapel");
        assert_eq!(view.items, [base.items[0].clone(), want, second]);
        Ok(())
    }

    #[test]
    fn a_missing_parent_is_refused_and_records_nothing() -> R {
        let dir = TestDir::new("owneritems", "refused")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let missing: Version = "0.1.0".parse().map_err(|e| format!("{e:?}"))?;
        let before = core.events_after(0).len();
        assert!(add(&mut core, "kapel", missing).is_err());
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn an_item_recorded_by_the_program_reaches_the_plan_view_until_removed() -> R {
        let dir = TestDir::new("owneritems", "entry")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let base = plan()?;
        let item = Item {
            id: "RULE-1".to_string(),
            title: "convert the rule".to_string(),
            parent: vec!["R-033".to_string()],
            wave: 3,
            unclear: false,
            view: false,
        };
        record_item_added(&mut core, "kapel", &base, &item)?;
        let events = core.events_after(0);
        assert_eq!(
            with_items(&base, events, "kapel").items,
            [base.items[0].clone(), item.clone()]
        );
        assert_eq!(
            with_cuts(&base, events, "kapel").items,
            [base.items[0].clone(), item.clone()]
        );
        let requirements = ["R-033".to_string()];
        let seen = crate::planview::view(&base, events, "kapel", &requirements);
        assert!(seen.plan.items.iter().any(|i| i.id == "RULE-1"));
        change(&mut core, "kapel", "removed", "RULE-1", None)?;
        assert_eq!(with_items(&base, core.events_after(0), "kapel"), base);
        Ok(())
    }
}
