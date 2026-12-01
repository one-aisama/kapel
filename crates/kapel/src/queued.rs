//! The queued unit one project merges next: the first in plan order (R-041, R-091).

use std::collections::HashSet;

use kapel_journal::{Recorded, State};
use kapel_model::UnitStatus;
use kapel_plan::PlanFile;

/// The first unit of the plan that is in the merge queue, is not held and has a hand-in of
/// `project`, with the handed-in commit.
pub fn next_queued(
    plan: &PlanFile,
    events: &[Recorded],
    project: &str,
    held: &HashSet<String>,
) -> Option<(String, String)> {
    let state = State::from_events(events);
    plan.units
        .iter()
        .filter(|unit| state.status(&unit.id) == Some(UnitStatus::InMergeQueue) && !held.contains(&unit.id))
        .find_map(|unit| Some((unit.id.clone(), handed_in(events, project, &unit.id)?)))
}

/// The commit of the latest accepted hand-in of `unit`.
fn handed_in(events: &[Recorded], project: &str, unit: &str) -> Option<String> {
    let mut latest = events.iter().rev().map(Recorded::event);
    let event = latest.find(|event| {
        event.kind == "result_handed_in" && event.project == project && event.unit.as_deref() == Some(unit)
    })?;
    Some(event.data.as_ref()?.get("commit")?.as_str()?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use kapel_journal::state::STATUS_KIND;
    use serde_json::{Value, json};

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(std::path::PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn record(
        core: &mut Core,
        kind: &str,
        project: &str,
        unit: &str,
        data: Value,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let who = json!({"role": "program"});
        let event = json!({"seq": 0, "kind": kind, "project": project, "who": who, "unit": unit, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    /// A unit that enters the merge queue after a hand-in of `project`.
    fn queue(core: &mut Core, project: &str, unit: &str, commit: &str) -> Result<(), Box<dyn std::error::Error>> {
        record(core, "result_handed_in", project, unit, json!({"commit": commit}))?;
        record(
            core,
            STATUS_KIND,
            project,
            unit,
            json!({"status": UnitStatus::InMergeQueue}),
        )
    }

    #[test]
    fn the_next_unit_is_picked_per_project_and_in_plan_order() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-queued-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let mut text = "wave = 1".to_owned();
        for id in ["U-1", "U-2", "U-3"] {
            text += &format!("\n[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"t\"\n");
            text += "files = []\nsize = 1\nwhat = \"w\"\n";
        }
        let plan = kapel_plan::parse_plan(&text).map_err(|error| format!("{error:?}"))?;
        queue(&mut core, "demo", "U-9", "outside")?;
        queue(&mut core, "demo", "U-3", "three")?;
        queue(&mut core, "other", "U-1", "foreign")?;
        queue(&mut core, "demo", "U-2", "old")?;
        record(&mut core, "result_handed_in", "demo", "U-2", json!({"commit": "two"}))?;
        let next = |held: &[&str]| {
            let held = held.iter().map(|id| (*id).to_owned()).collect();
            next_queued(&plan, core.events_after(0), "demo", &held)
        };
        let picked = |unit: &str, commit: &str| Some((unit.to_owned(), commit.to_owned()));
        assert_eq!(next(&[]), picked("U-2", "two"));
        assert_eq!(next(&["U-2"]), picked("U-3", "three"));
        assert_eq!(next(&["U-2", "U-3"]), None);
        Ok(())
    }
}
