//! Plan changes recorded in the journal with the center as author (R-014, R-099, R-105).

use crate::base::draft;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded};
use kapel_metrics::kind::PLAN_CHANGE;
use kapel_model::Role;
use serde_json::json;

/// The plan_change event draft: `change` is added, removed or changed; `parent` lists the parent items.
pub fn plan_change_event(change: &str, item: &str, parent: &[String], who: Role) -> Event {
    let data = json!({ "change": change, "item": item, "parent": parent });
    draft(PLAN_CHANGE, who, Some(item), data)
}

/// Why a plan change was not recorded.
#[derive(Debug)]
pub enum PlanRecordError {
    /// Only the center changes the plan (R-014).
    NotCenter(Role),
    /// The change is not added, removed or changed.
    UnknownChange(String),
    Core(CoreError),
}

impl From<CoreError> for PlanRecordError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

/// Appends a plan change through the core; any author but the center, or an unknown change, is refused (R-014).
pub fn record_plan_change(
    core: &mut Core,
    change: &str,
    item: &str,
    parent: &[String],
    who: Role,
) -> Result<Recorded, PlanRecordError> {
    if who != Role::Center {
        return Err(PlanRecordError::NotCenter(who));
    }
    if !["added", "removed", "changed"].contains(&change) {
        return Err(PlanRecordError::UnknownChange(change.to_string()));
    }
    Ok(core.record(plan_change_event(change, item, parent, who))?.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_metrics::plan::{PlanChange, items_without_parent};
    use kapel_metrics::waiting::EventView;

    fn temp_core(name: &str) -> (std::path::PathBuf, Core) {
        let dir = std::env::temp_dir().join(format!("kapel-wire-plan-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let core = Core::open(&dir.join("journal.jsonl")).unwrap();
        (dir, core)
    }

    #[test]
    fn added_changes_are_read_back_with_and_without_a_parent() {
        let (dir, mut core) = temp_core("added");
        let parent = vec!["R-031".to_string()];
        let with = record_plan_change(&mut core, "added", "U-1", &parent, Role::Center).unwrap();
        let without = record_plan_change(&mut core, "added", "U-2", &[], Role::Center).unwrap();
        let views: Vec<EventView> = core.events_after(0).iter().map(EventView::from).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        let read = |r: &Recorded| PlanChange::from_data(r.event().data.as_ref().unwrap());
        assert_eq!(read(&with), Some(PlanChange::Added { has_parent: true }));
        assert_eq!(read(&without), Some(PlanChange::Added { has_parent: false }));
        assert_eq!(items_without_parent(&views), 1);
    }

    #[test]
    fn a_change_by_an_executor_is_refused_and_nothing_is_recorded() {
        let (dir, mut core) = temp_core("refused");
        let before = core.events_after(0).len();
        let r = record_plan_change(&mut core, "added", "U-1", &[], Role::Executor);
        let after = core.events_after(0).len();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(r, Err(PlanRecordError::NotCenter(Role::Executor))));
        assert_eq!(before, after);
    }
}
