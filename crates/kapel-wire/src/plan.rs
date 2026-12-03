//! Plan changes recorded in the journal with the center as author (R-014, R-099, R-105).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded};
use kapel_metrics::kind::PLAN_CHANGE;
use kapel_model::Role;
use serde_json::json;

/// The plan_change event draft: `change` is added, removed or changed; `parent` lists the parent items.
pub fn plan_change_event(project: &str, change: &str, item: &str, parent: &[String], who: Role) -> Event {
    let data = json!({ "change": change, "item": item, "parent": parent });
    draft_in(project, PLAN_CHANGE, who, Some(item), data)
}

/// Why a plan change was not recorded.
#[derive(Debug)]
pub enum PlanRecordError {
    /// Only the center changes the plan (R-014).
    NotCenter(Role),
    /// The change is not added, removed or changed.
    UnknownChange(String),
    /// The change says no reason (R-031).
    BlankReason,
    Core(CoreError),
}

impl From<CoreError> for PlanRecordError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

/// Appends a plan change with its reason and what it affects (R-031) through the core; any author but the
/// center, an unknown change or a blank reason is refused (R-014).
#[allow(clippy::too_many_arguments, reason = "each argument is one field of the record")]
pub fn record_plan_change(
    core: &mut Core,
    project: &str,
    change: &str,
    item: &str,
    parent: &[String],
    who: Role,
    why: &str,
    affects: &[String],
) -> Result<Recorded, PlanRecordError> {
    if who != Role::Center {
        return Err(PlanRecordError::NotCenter(who));
    }
    if !["added", "removed", "changed"].contains(&change) {
        return Err(PlanRecordError::UnknownChange(change.to_string()));
    }
    if why.trim().is_empty() {
        return Err(PlanRecordError::BlankReason);
    }
    let mut event = plan_change_event(project, change, item, parent, who);
    if let Some(data) = &mut event.data {
        data["why"] = json!(why);
        data["affects"] = json!(affects);
    }
    Ok(core.record(event)?.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_metrics::plan::{PlanChange, items_without_parent};
    use kapel_metrics::waiting::EventView;

    fn temp_core(name: &str) -> (TestDir, Core) {
        let dir = TestDir::new("plan", name).unwrap();
        let core = Core::open(&dir.join("journal.jsonl")).unwrap();
        (dir, core)
    }

    #[test]
    fn added_changes_are_read_back_with_and_without_a_parent() {
        let (_dir, mut core) = temp_core("added");
        let parent = vec!["R-031".to_string()];
        let with = record_plan_change(&mut core, "p1", "added", "U-1", &parent, Role::Center, "new", &[]).unwrap();
        let without = record_plan_change(&mut core, "p1", "added", "U-2", &[], Role::Center, "new", &[]).unwrap();
        let views: Vec<EventView> = core.events_after(0).iter().map(EventView::from).collect();
        let read = |r: &Recorded| PlanChange::from_data(r.event().data.as_ref().unwrap());
        assert_eq!(read(&with), Some(PlanChange::Added { has_parent: true }));
        assert_eq!(read(&without), Some(PlanChange::Added { has_parent: false }));
        assert_eq!(items_without_parent(&views), 1);
    }

    #[test]
    fn the_same_item_id_in_two_projects_keeps_its_own_project() {
        let (_dir, mut core) = temp_core("projects");
        for project in ["p1", "p2"] {
            record_plan_change(&mut core, project, "added", "U-1", &[], Role::Center, "new", &[]).unwrap();
        }
        let events = core.events_after(0).iter().map(Recorded::event);
        let changes = events.filter(|e| e.kind == PLAN_CHANGE);
        let got: Vec<_> = changes.map(|e| (e.project.as_str(), e.unit.as_deref())).collect();
        assert_eq!(got, [("p1", Some("U-1")), ("p2", Some("U-1"))]);
    }

    #[test]
    fn a_change_by_an_executor_is_refused_and_nothing_is_recorded() {
        let (_dir, mut core) = temp_core("refused");
        let before = core.events_after(0).len();
        let r = record_plan_change(&mut core, "p1", "added", "U-1", &[], Role::Executor, "new", &[]);
        let after = core.events_after(0).len();
        assert!(matches!(r, Err(PlanRecordError::NotCenter(Role::Executor))));
        assert_eq!(before, after);
    }

    #[test]
    fn a_blank_reason_is_refused_and_nothing_is_recorded() {
        let (_dir, mut core) = temp_core("blank");
        let before = core.events_after(0).len();
        let r = record_plan_change(&mut core, "p1", "added", "U-1", &[], Role::Center, " \n", &[]);
        assert!(matches!(r, Err(PlanRecordError::BlankReason)));
        assert_eq!(core.events_after(0).len(), before);
    }
}
