//! The plan file rebuilt from the journal's records of its changes (R-031).

use kapel_journal::{Event, Recorded};
use kapel_metrics::kind::PLAN_CHANGE;
use kapel_plan::{Item, PlanFile, Unit};
use serde_json::Value;

/// The events of a project's folds: a slice of the journal or the project's events from the index.
pub trait Events<'a>: IntoIterator<Item = &'a Recorded> + Clone {}
impl<'a, T: IntoIterator<Item = &'a Recorded> + Clone> Events<'a> for T {}

const SOURCE: &str = "plan_file";
const HEADER: &str = "plan_header";

/// The project's plan as its journal tells it, items and units in the order first added; `None` without
/// a plan_header.
pub fn from_journal(events: &[Recorded], project: &str) -> Option<PlanFile> {
    let mut headers = events.iter().rev().map(Recorded::event);
    let header = headers.find(|e| e.kind == HEADER && e.project == project)?;
    // The header holds the wave and the settings; the lists of a plan default to empty.
    let mut plan: PlanFile = serde_json::from_value(header.data.clone()?).ok()?;
    (plan.items, plan.units) = fold(events, project, true);
    Some(plan)
}

/// The last recorded entry of the item and of each unit last recorded under it, removed ones included.
pub fn last_entry_of<'a>(events: impl Events<'a>, project: &str, id: &str) -> Option<(Item, Vec<Unit>)> {
    let (items, mut units) = fold(events, project, false);
    let item = items.into_iter().find(|i| i.id == id)?;
    units.retain(|u| u.item == id);
    Some((item, units))
}

/// Folds the plan file changes of the project; a removal drops its entry only when `drop_removed`.
fn fold<'a>(events: impl Events<'a>, project: &str, drop_removed: bool) -> (Vec<Item>, Vec<Unit>) {
    let (mut items, mut units) = (Vec::<Item>::new(), Vec::<Unit>::new());
    let events = events.into_iter().map(Recorded::event);
    for event in events.filter(|e| e.kind == PLAN_CHANGE && e.project == project) {
        let Some((data, id)) = source_data(event) else {
            continue;
        };
        if data["change"] == "removed" {
            if drop_removed {
                items.retain(|i| i.id != *id);
                units.retain(|u| u.id != *id);
            }
        } else if data["entry_kind"] == "item" {
            if let Ok(item) = serde_json::from_value::<Item>(data["entry"].clone()) {
                put(&mut items, item, |i| i.id == *id);
            }
        } else if let Ok(unit) = serde_json::from_value::<Unit>(data["entry"].clone()) {
            put(&mut units, unit, |u| u.id == *id);
        }
    }
    (items, units)
}

/// The data and the id of a change that came from the plan file.
fn source_data(event: &Event) -> Option<(&Value, &String)> {
    let data = event.data.as_ref().filter(|d| d["source"] == SOURCE)?;
    Some((data, event.unit.as_ref()?))
}

/// Replaces the entry that is the same in its place, or adds the new one at the end.
fn put<T>(list: &mut Vec<T>, new: T, same: impl Fn(&T) -> bool) {
    match list.iter_mut().find(|old| same(old)) {
        Some(old) => *old = new,
        None => list.push(new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planjournal::record_plan_file;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_plan::parse_plan;

    type R = Result<(), Box<dyn std::error::Error>>;

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "First", parent = ["R-1"], wave = 1 }]
unit = [
  { id = "U-1", item = "P-1", title = "One", files = ["a.rs"], size = 10, what = "x" },
  { id = "U-2", item = "P-1", title = "Two", files = ["b.rs"], size = 10, what = "y" },
]
"#;

    fn plan(text: &str) -> PlanFile {
        parse_plan(text).unwrap_or_else(|e| panic!("{e:?}"))
    }

    fn open(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("planrebuild", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn the_rebuild_equals_the_plan_after_add_change_and_removal() -> R {
        let (_dir, mut core) = open("rebuild")?;
        let mut written = plan(PLAN);
        record_plan_file(&mut core, "p", &written)?;
        assert_eq!(from_journal(core.events_after(0), "p"), Some(written.clone()));
        let mut added = written.units[1].clone();
        added.id = "U-3".into();
        written.units.push(added);
        record_plan_file(&mut core, "p", &written)?;
        assert_eq!(from_journal(core.events_after(0), "p"), Some(written.clone()));
        written.wave = 2;
        written.units[0].title = "Uno".into();
        record_plan_file(&mut core, "p", &written)?;
        assert_eq!(from_journal(core.events_after(0), "p"), Some(written.clone()));
        written.units.remove(1);
        record_plan_file(&mut core, "p", &written)?;
        assert_eq!(from_journal(core.events_after(0), "p"), Some(written));
        Ok(())
    }

    #[test]
    fn the_last_entry_of_a_removed_item_keeps_its_units() -> R {
        let (_dir, mut core) = open("last")?;
        record_plan_file(&mut core, "p", &plan(PLAN))?;
        let edited = plan(&PLAN.replace("\"First\"", "\"Renamed\""));
        record_plan_file(&mut core, "p", &edited)?;
        record_plan_file(&mut core, "p", &plan("wave = 1"))?;
        let events = core.events_after(0);
        assert_eq!(from_journal(events, "p"), Some(plan("wave = 1")));
        let last = last_entry_of(events, "p", "P-1");
        assert_eq!(last, Some((edited.items[0].clone(), edited.units.clone())));
        assert_eq!(last_entry_of(events, "p", "P-9"), None);
        Ok(())
    }

    #[test]
    fn two_projects_do_not_mix() -> R {
        let (_dir, mut core) = open("projects")?;
        let first = plan(PLAN);
        let second = plan(&PLAN.replace("wave = 1\n", "wave = 3\n").replace("\"One\"", "\"Other\""));
        record_plan_file(&mut core, "p", &first)?;
        record_plan_file(&mut core, "q", &second)?;
        record_plan_file(&mut core, "q", &plan("wave = 3"))?;
        assert_eq!(from_journal(core.events_after(0), "p"), Some(first));
        assert_eq!(from_journal(core.events_after(0), "q"), Some(plan("wave = 3")));
        Ok(())
    }

    #[test]
    fn an_empty_journal_gives_none() -> R {
        let (_dir, core) = open("empty")?;
        assert_eq!(from_journal(core.events_after(0), "p"), None);
        assert_eq!(last_entry_of(core.events_after(0), "p", "P-1"), None);
        Ok(())
    }
}
