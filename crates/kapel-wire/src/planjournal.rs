//! Changes of the plan file recorded in the journal as program events (R-098).

use crate::base::draft_in;
use crate::plan::plan_change_event;
use crate::rulereport::rule_items;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Event;
use kapel_metrics::kind::PLAN_CHANGE;
use kapel_model::Role;
use kapel_plan::{Item, PlanFile, affects};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const SOURCE: &str = "plan_file";
const HEADER: &str = "plan_header";
const WHY: &str = "the plan file changed";

/// What the journal says about each id of this source: the last digest (empty for an old record without
/// the entry, so that it is recorded again), or `None` once removed.
fn known(core: &Core, project: &str) -> BTreeMap<String, Option<String>> {
    let events = core.events_after(0).iter().map(|r| r.event());
    let mut seen = BTreeMap::new();
    for e in events.filter(|e| e.kind == PLAN_CHANGE && e.project == project) {
        let (Some(data), Some(id)) = (e.data.as_ref(), e.unit.as_ref()) else {
            continue;
        };
        if data["source"] == SOURCE {
            let held = data.get("entry").and(data["digest"].as_str()).unwrap_or_default();
            let digest = (data["change"] != "removed").then(|| held.to_string());
            seen.insert(id.clone(), digest);
        }
    }
    seen
}

/// Marks the event with the source, the digest of the entry, the reason and what the change affects.
fn tag(event: &mut Event, digest: &str, plan: &PlanFile, id: &str) {
    if let Some(Value::Object(data)) = event.data.as_mut() {
        data.insert("source".into(), SOURCE.into());
        data.insert("digest".into(), digest.into());
        data.insert("why".into(), WHY.into());
        data.insert("affects".into(), affects(plan, id).into());
    }
}

/// The plan_header event of the wave and settings, unless the project's last one says the same.
fn header(core: &Core, project: &str, plan: &PlanFile) -> Option<Event> {
    let data = json!({ "wave": plan.wave, "settings": plan.settings });
    let mut events = core.events_after(0).iter().rev().map(|r| r.event());
    let last = events.find(|e| e.kind == HEADER && e.project == project);
    if last.is_some_and(|e| e.data.as_ref() == Some(&data)) {
        return None;
    }
    Some(draft_in(project, HEADER, Role::Program, None, data))
}

/// Records one added plan_change event for the item, shaped as `record_plan_file` records an added item.
pub fn record_item_added(core: &mut Core, project: &str, plan: &PlanFile, item: &Item) -> Result<(), CoreError> {
    let entry = json!(item);
    let digest = format!("{:x}", Sha256::digest(entry.to_string()));
    let mut event = plan_change_event(project, "added", &item.id, &item.parent, Role::Program);
    tag(&mut event, &digest, plan, &item.id);
    if let Some(data) = event.data.as_mut() {
        data["entry"] = entry;
        data["entry_kind"] = json!("item");
    }
    core.record(event)?;
    Ok(())
}

/// Records one plan_change event per difference between the plan file and the journal and returns their
/// number; a new wave or settings add one plan_header event, which is not counted.
pub fn record_plan_file(core: &mut Core, project: &str, plan: &PlanFile) -> Result<usize, CoreError> {
    let mut entries: Vec<(&str, Vec<String>, &str, Value)> = Vec::new();
    let from_rules = rule_items(core.events_after(0), project);
    let extra = from_rules.iter().filter(|r| plan.items.iter().all(|i| i.id != r.id));
    for i in plan.items.iter().chain(extra) {
        entries.push((&i.id, i.parent.clone(), "item", json!(i)));
    }
    for u in &plan.units {
        entries.push((&u.id, vec![u.item.clone()], "unit", json!(u)));
    }
    let seen = known(core, project);
    let mut events = Vec::new();
    for (id, parent, kind, entry) in &entries {
        let digest = format!("{:x}", Sha256::digest(entry.to_string()));
        let change = match seen.get(*id) {
            Some(Some(old)) if *old == digest => continue,
            Some(Some(_)) => "changed",
            _ => "added",
        };
        let mut event = plan_change_event(project, change, id, parent, Role::Program);
        tag(&mut event, &digest, plan, id);
        if let Some(data) = event.data.as_mut() {
            data["entry"] = entry.clone();
            data["entry_kind"] = json!(kind);
        }
        events.push(event);
    }
    for (id, digest) in &seen {
        if digest.is_some() && !entries.iter().any(|(e, ..)| e == id) {
            let mut event = plan_change_event(project, "removed", id, &[], Role::Program);
            tag(&mut event, "", plan, id);
            events.push(event);
        }
    }
    let count = events.len();
    let header = header(core, project, plan);
    core.batch(|core| {
        for event in header.into_iter().chain(events) {
            core.record(event)?;
        }
        Ok::<_, CoreError>(())
    })?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_plan::{Item, Unit, parse_plan};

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
        let dir = TestDir::new("planjournal", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn the_first_call_adds_all_and_the_second_records_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = open("first")?;
        assert_eq!(record_plan_file(&mut core, "p", &plan(PLAN))?, 3);
        assert_eq!(record_plan_file(&mut core, "p", &plan(PLAN))?, 0);
        let mut parents = core
            .events_after(0)
            .iter()
            .filter_map(|r| r.event().data.as_ref()?.get("parent").cloned());
        assert_eq!(parents.next_back(), Some(json!(["P-1"])));
        Ok(())
    }

    #[test]
    fn an_edited_title_is_one_change_and_a_dropped_unit_one_removal() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = open("edit")?;
        record_plan_file(&mut core, "p", &plan(PLAN))?;
        let edited = PLAN.replace("\"One\"", "\"Uno\"");
        assert_eq!(record_plan_file(&mut core, "p", &plan(&edited))?, 1);
        let changed = core.events_after(0).last().and_then(|r| r.event().data.clone());
        assert_eq!(
            changed.map(|d| (d["change"].clone(), d["item"].clone())),
            Some((json!("changed"), json!("U-1")))
        );
        let dropped = edited.replace(
            "  { id = \"U-2\", item = \"P-1\", title = \"Two\", files = [\"b.rs\"], size = 10, what = \"y\" },\n",
            "",
        );
        assert_eq!(record_plan_file(&mut core, "p", &plan(&dropped))?, 1);
        let last = core.events_after(0).last().and_then(|r| r.event().data.clone());
        assert_eq!(
            last.map(|d| (d["change"].clone(), d["item"].clone())),
            Some((json!("removed"), json!("U-2")))
        );
        assert_eq!(record_plan_file(&mut core, "p", &plan(&dropped))?, 0);
        Ok(())
    }

    #[test]
    fn a_rule_item_enters_the_plan_once_and_survives_the_next_record() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = open("rule")?;
        let written = plan(PLAN);
        record_plan_file(&mut core, "p", &written)?;
        let known = vec!["R-9".to_string()];
        crate::rulereport::apply(&mut core, "p", &written, 1, &known, "VIOLATED: R-9 | a.rs", "rev")?;
        let events = core.events_after(0);
        let rebuilt = crate::planrebuild::from_journal(events, "p").ok_or("no plan")?;
        let found = rebuilt.items.iter().find(|i| i.id == "RULE-1");
        assert_eq!(found.map(|i| i.parent.clone()), Some(vec!["R-9".to_string()]));
        let before = data_of(&core, PLAN_CHANGE).len();
        assert_eq!(record_plan_file(&mut core, "p", &written)?, 0);
        assert_eq!(data_of(&core, PLAN_CHANGE).len(), before);
        Ok(())
    }

    fn data_of(core: &Core, kind: &str) -> Vec<Value> {
        let events = core.events_after(0).iter().map(|r| r.event());
        let of_kind = events.filter(|e| e.kind == kind);
        of_kind.filter_map(|e| e.data.clone()).collect()
    }

    #[test]
    fn the_entries_read_back_equal_to_the_plan() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = open("entries")?;
        let written = plan(&PLAN.replace("what = \"y\"", "what = \"y\", deps = [\"U-1\"], needs = '{}'"));
        record_plan_file(&mut core, "p", &written)?;
        let (mut items, mut units) = (Vec::new(), Vec::new());
        for data in data_of(&core, PLAN_CHANGE) {
            assert_eq!(data["why"], WHY);
            let id = data["item"].as_str().unwrap_or_default();
            assert_eq!(data["affects"], json!(affects(&written, id)));
            match data["entry_kind"].as_str() {
                Some("item") => items.push(serde_json::from_value::<Item>(data["entry"].clone())?),
                _ => units.push(serde_json::from_value::<Unit>(data["entry"].clone())?),
            }
        }
        assert_eq!((items, units), (written.items.clone(), written.units.clone()));
        record_plan_file(&mut core, "p", &plan("wave = 1"))?;
        let removed = data_of(&core, PLAN_CHANGE).pop().unwrap_or_default();
        assert_eq!(
            (&removed["change"], &removed["why"], &removed["affects"]),
            (&json!("removed"), &json!(WHY), &json!([]))
        );
        Ok(())
    }

    #[test]
    fn a_header_change_records_one_plan_header() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = open("header")?;
        record_plan_file(&mut core, "p", &plan(PLAN))?;
        let mut edited = plan(PLAN);
        edited.settings.unit_size_limit = 150;
        let before = core.events_after(0).len();
        assert_eq!(record_plan_file(&mut core, "p", &edited)?, 0);
        assert_eq!(record_plan_file(&mut core, "p", &edited)?, 0);
        assert_eq!(core.events_after(0).len(), before + 1);
        let headers = data_of(&core, HEADER);
        assert_eq!(headers.len(), 2);
        assert_eq!(headers[1], json!({ "wave": 1, "settings": edited.settings }));
        Ok(())
    }

    #[test]
    fn an_old_record_without_the_entry_is_recorded_again_once() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = open("old")?;
        let mut old = plan_change_event("p", "added", "P-1", &[], Role::Program);
        if let Some(data) = old.data.as_mut() {
            data["source"] = json!(SOURCE);
            data["digest"] = json!("old");
        }
        core.record(old)?;
        assert_eq!(record_plan_file(&mut core, "p", &plan(PLAN))?, 3);
        let first = &data_of(&core, PLAN_CHANGE)[1];
        assert_eq!((&first["change"], &first["item"]), (&json!("changed"), &json!("P-1")));
        assert_eq!(record_plan_file(&mut core, "p", &plan(PLAN))?, 0);
        Ok(())
    }

    #[test]
    fn another_project_is_separate() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = open("projects")?;
        record_plan_file(&mut core, "p", &plan(PLAN))?;
        assert_eq!(record_plan_file(&mut core, "q", &plan(PLAN))?, 3);
        Ok(())
    }
}
