//! Ways of work recorded in the journal (R-013).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{KAPEL_WIDE, Recorded};
use kapel_model::Role;
use kapel_sessions::{PrepareTasks, WayError, WayOfWork, WayTable};
use serde_json::{Value, json};

const KIND: &str = "way_set";

const TASKS: [(PrepareTasks, &str); 2] = [
    (PrepareTasks::PerUnit, "per_unit"),
    (PrepareTasks::PerModuleBatch, "per_module_batch"),
];

/// Appends one way of work chosen for a model to the journal.
pub fn record_way_set(core: &mut Core, model: &str, way: WayOfWork, who: &str, why: &str) -> Result<(), CoreError> {
    let tasks = TASKS
        .iter()
        .find(|(t, _)| *t == way.prepare_tasks)
        .map_or("", |(_, name)| name);
    let data = json!({
        "model": model,
        "prepare_tasks": tasks,
        "max_unit_lines": way.max_unit_lines,
        "who": who,
        "why": why,
    });
    core.record(draft_in(KAPEL_WIDE, KIND, Role::Program, None, data))
        .map(drop)
}

fn way_from(data: &Value) -> Option<(String, WayOfWork)> {
    let model = data.get("model")?.as_str()?.to_owned();
    let tasks = data.get("prepare_tasks")?.as_str()?;
    let way = WayOfWork {
        prepare_tasks: TASKS.iter().find(|(_, name)| *name == tasks)?.0,
        max_unit_lines: u32::try_from(data.get("max_unit_lines")?.as_u64()?).ok()?,
    };
    Some((model, way))
}

/// The way table rebuilt from the events in order; a malformed event is skipped.
pub fn way_table_from_events(default: WayOfWork, events: &[Recorded]) -> Result<WayTable, WayError> {
    let mut table = WayTable::new(default)?;
    events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == KIND)
        .filter_map(|e| way_from(e.data.as_ref()?))
        .for_each(|(model, way)| {
            let _ = table.set(&model, way);
        });
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    type R = Result<(), Box<dyn std::error::Error>>;

    const DEFAULT: WayOfWork = WayOfWork {
        prepare_tasks: PrepareTasks::PerUnit,
        max_unit_lines: 150,
    };
    const BATCH: WayOfWork = WayOfWork {
        prepare_tasks: PrepareTasks::PerModuleBatch,
        max_unit_lines: 400,
    };

    fn open(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("workway", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn recorded_way_is_returned_and_unknown_model_gets_default() -> R {
        let (_dir, mut core) = open("known")?;
        record_way_set(&mut core, "opus", BATCH, "owner", "big model")?;
        let table = way_table_from_events(DEFAULT, core.events_after(0))?;
        assert_eq!(table.way_for("opus"), BATCH);
        assert_eq!(table.way_for("haiku"), DEFAULT);
        Ok(())
    }

    #[test]
    fn later_event_for_the_same_model_wins() -> R {
        let (_dir, mut core) = open("later")?;
        record_way_set(&mut core, "opus", BATCH, "owner", "first")?;
        record_way_set(&mut core, "opus", DEFAULT, "owner", "second")?;
        let table = way_table_from_events(DEFAULT, core.events_after(0))?;
        assert_eq!(table.way_for("opus"), DEFAULT);
        let project = core.events_after(0).last().map(|r| r.event().project.as_str());
        assert_eq!(project, Some(KAPEL_WIDE));
        Ok(())
    }
}
