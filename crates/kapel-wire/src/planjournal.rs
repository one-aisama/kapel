//! Changes of the plan file recorded in the journal as program events (R-098).

use crate::plan::plan_change_event;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Event;
use kapel_metrics::kind::PLAN_CHANGE;
use kapel_model::Role;
use kapel_plan::PlanFile;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const SOURCE: &str = "plan_file";

/// What the journal says about each id of this source: the last digest, or `None` once removed.
fn known(core: &Core, project: &str) -> BTreeMap<String, Option<String>> {
    let events = core.events_after(0).iter().map(|r| r.event());
    let mut seen = BTreeMap::new();
    for e in events.filter(|e| e.kind == PLAN_CHANGE && e.project == project) {
        let (Some(data), Some(id)) = (e.data.as_ref(), e.unit.as_ref()) else {
            continue;
        };
        if data["source"] == SOURCE {
            let digest = (data["change"] != "removed").then(|| data["digest"].as_str().unwrap_or_default().to_string());
            seen.insert(id.clone(), digest);
        }
    }
    seen
}

/// Marks the event with the source and the digest of the entry.
fn tag(event: &mut Event, digest: &str) {
    if let Some(Value::Object(data)) = event.data.as_mut() {
        data.insert("source".into(), SOURCE.into());
        data.insert("digest".into(), digest.into());
    }
}

/// Records one plan_change event per difference between the plan file and the journal; returns their number.
pub fn record_plan_file(core: &mut Core, project: &str, plan: &PlanFile) -> Result<usize, CoreError> {
    let mut entries: Vec<(&str, Vec<String>, Value)> = Vec::new();
    for i in &plan.items {
        let fields = json!([i.title, i.parent, i.wave, i.unclear, i.view]);
        entries.push((&i.id, i.parent.clone(), fields));
    }
    for u in &plan.units {
        let cut = format!("{:?}", u.cut);
        let fields = json!([
            u.item,
            u.title,
            u.deps,
            u.files,
            u.size,
            u.check,
            u.what,
            cut,
            u.contract,
            u.size_limit
        ]);
        entries.push((&u.id, vec![u.item.clone()], fields));
    }
    let seen = known(core, project);
    let mut events = Vec::new();
    for (id, parent, fields) in &entries {
        let digest = format!("{:x}", Sha256::digest(fields.to_string()));
        let change = match seen.get(*id) {
            Some(Some(old)) if *old == digest => continue,
            Some(Some(_)) => "changed",
            _ => "added",
        };
        let mut event = plan_change_event(project, change, id, parent, Role::Program);
        tag(&mut event, &digest);
        events.push(event);
    }
    for (id, digest) in &seen {
        if digest.is_some() && !entries.iter().any(|(e, _, _)| e == id) {
            let mut event = plan_change_event(project, "removed", id, &[], Role::Program);
            tag(&mut event, "");
            events.push(event);
        }
    }
    let count = events.len();
    core.batch(|core| {
        for event in events {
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
    use kapel_plan::parse_plan;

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
    fn another_project_is_separate() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = open("projects")?;
        record_plan_file(&mut core, "p", &plan(PLAN))?;
        assert_eq!(record_plan_file(&mut core, "q", &plan(PLAN))?, 3);
        Ok(())
    }
}
