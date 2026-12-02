//! Admission to the main branch goes through the fresh map check, and a map refusal is recorded (R-076).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Recorded, state::STATUS_KIND};
use kapel_merge::mapcheck::MapVerdict;
use kapel_merge::mapqueue::{FreshTree, MapAdmitError, admit_fresh_map};
use kapel_merge::queue::{Admitted, Check, Queue};
use kapel_model::{Role, UnitStatus};
use serde_json::json;

#[derive(Debug)]
pub enum MergeAdmitError {
    /// The map or the queue refused the stack.
    Refused(MapAdmitError),
    /// The map refusal could not be recorded.
    Core(CoreError),
    /// This unit of the checked stack left the merge queue and has not entered it again (R-134).
    LeftQueue(String),
}

/// Whether the journal's latest word on the unit and the merge queue is that it left (R-041).
fn left_queue(events: &[Recorded], project: &str, unit: &str) -> bool {
    let entered = json!(UnitStatus::InMergeQueue);
    let of_unit = events.iter().rev().map(Recorded::event);
    let mut of_unit = of_unit.filter(|e| e.project == project && e.unit.as_deref() == Some(unit));
    let latest = of_unit.find_map(|e| {
        let status = e.data.as_ref().and_then(|data| data.get("status"));
        let enters = e.kind == STATUS_KIND && status == Some(&entered);
        (enters || e.kind == "queue_left").then_some(!enters)
    });
    latest.unwrap_or(false)
}

/// Admits a checked stack; a map refusal records `map_refused`. The caller applies the result.
/// A stack with a unit that left the queue is refused first, with nothing recorded.
pub fn admit_checked(
    core: &mut Core,
    project: &str,
    queue: &mut Queue,
    check: &Check,
    green: bool,
    tree: &impl FreshTree,
) -> Result<Admitted, MergeAdmitError> {
    let mut stacked = queue.entries.iter().filter(|e| check.stack.contains(&e.change));
    if let Some(gone) = stacked.find(|e| left_queue(core.events_after(0), project, &e.unit)) {
        return Err(MergeAdmitError::LeftQueue(gone.unit.clone()));
    }
    let refused = match admit_fresh_map(queue, check, green, tree) {
        Ok(admitted) => return Ok(admitted),
        Err(refused) => refused,
    };
    let found = match &refused {
        MapAdmitError::Map(MapVerdict::Stale { modules }) => Some(("stale", modules)),
        MapAdmitError::Map(MapVerdict::MissingHeader(modules)) => Some(("missing_header", modules)),
        MapAdmitError::Map(MapVerdict::Fresh) | MapAdmitError::Queue(_) => None,
    };
    if let Some((reason, modules)) = found {
        let data = json!({"reason": reason, "modules": modules, "stack": &check.stack});
        let mut event = draft_in(project, "map_refused", Role::Program, None, data);
        event.commit = check.stack.last().cloned();
        core.record(event).map_err(MergeAdmitError::Core)?;
    }
    Err(MergeAdmitError::Refused(refused))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::freshtree::CheckedTree;
    use crate::mergeapply::apply_merge;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_journal::State;
    use kapel_merge::queue::{AdmitError, Entry};
    use kapel_model::UnitStatus::{AtGate, InList, InMergeQueue, Merged, Running};
    use kapel_plan::MoveProof;
    use std::collections::HashMap;
    use std::error::Error;
    use std::fs;
    use std::path::Path;

    type R = Result<(), Box<dyn Error>>;

    const MODULE: &str = "crates/demo/src/lib.rs";
    const MAP: &str = "docs/map.md";

    /// A journal with U-1 in the merge queue, and a tree whose module header changed after the map was built.
    fn setup(name: &str) -> Result<(TestDir, Core, Queue, String), Box<dyn Error>> {
        let dir = TestDir::new("mergeadmit", name)?;
        fs::create_dir_all(dir.join("crates/demo/src"))?;
        fs::create_dir_all(dir.join("docs"))?;
        fs::write(dir.join(MODULE), "//! Demo.\n")?;
        let built = || CheckedTree::read(&dir, Path::new(MAP)).map(|t| t.rebuild_map());
        let old = built()?.map_err(|missing| missing.join(", "))?;
        fs::write(dir.join(MAP), old)?;
        fs::write(dir.join(MODULE), "//! Changed.\n")?;
        let new = built()?.map_err(|missing| missing.join(", "))?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let proof = MoveProof {
            merged: true,
            full_run_green: false,
        };
        for status in [InList, Running, AtGate, InMergeQueue] {
            record_move_in(&mut core, "demo", "U-1", status, Role::Program, &proof)
                .map_err(|error| format!("{error:?}"))?;
        }
        let mut queue = Queue::new("m0");
        let entry = Entry {
            unit: "U-1".into(),
            change: "c1".into(),
        };
        queue.push(entry).map_err(|error| format!("{error:?}"))?;
        Ok((dir, core, queue, new))
    }

    fn check(base: &str) -> Check {
        Check {
            base: base.into(),
            stack: vec!["c1".into()],
        }
    }

    fn refusals(core: &Core) -> Vec<kapel_journal::Event> {
        let events = core.events_after(0).iter().map(|r| r.event());
        events.filter(|e| e.kind == "map_refused").cloned().collect()
    }

    #[test]
    fn stale_map_is_refused_and_recorded_then_the_rebuilt_map_merges() -> R {
        let (dir, mut core, mut queue, new) = setup("stale")?;
        let before = queue.clone();
        let tree = CheckedTree::read(&dir, Path::new(MAP))?;
        let refused = admit_checked(&mut core, "demo", &mut queue, &check("m0"), true, &tree);
        let stale = MapVerdict::Stale {
            modules: vec![MODULE.into()],
        };
        assert!(matches!(refused, Err(MergeAdmitError::Refused(MapAdmitError::Map(v))) if v == stale));
        assert_eq!(queue, before);
        let events = refusals(&core);
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!((event.who.role, &event.unit), (Role::Program, &None));
        assert_eq!(event.project, "demo");
        assert_eq!(event.commit.as_deref(), Some("c1"));
        let data = json!({"reason": "stale", "modules": [MODULE], "stack": ["c1"]});
        assert_eq!(event.data, Some(data));

        fs::write(dir.join(MAP), new)?;
        let tree = CheckedTree::read(&dir, Path::new(MAP))?;
        let admitted = admit_checked(&mut core, "demo", &mut queue, &check("m0"), true, &tree)
            .map_err(|error| format!("{error:?}"))?;
        apply_merge(&mut core, "demo", &admitted, &HashMap::new()).map_err(|error| format!("{error:?}"))?;
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("demo", "U-1"), Some(Merged));
        assert_eq!(refusals(&core).len(), 1);
        Ok(())
    }

    #[test]
    fn source_without_a_header_is_refused_and_recorded_as_missing_header() -> R {
        let (dir, mut core, mut queue, _) = setup("noheader")?;
        fs::write(dir.join(MODULE), "fn demo() {}\n")?;
        let before = queue.clone();
        let tree = CheckedTree::read(&dir, Path::new(MAP))?;
        let refused = admit_checked(&mut core, "demo", &mut queue, &check("m0"), true, &tree);
        let missing = MapVerdict::MissingHeader(vec![MODULE.into()]);
        assert!(matches!(refused, Err(MergeAdmitError::Refused(MapAdmitError::Map(v))) if v == missing));
        assert_eq!(queue, before);
        let events = refusals(&core);
        assert_eq!(events.len(), 1);
        let data = json!({"reason": "missing_header", "modules": [MODULE], "stack": ["c1"]});
        assert_eq!(events[0].data, Some(data));
        Ok(())
    }

    #[test]
    fn stale_base_is_the_queue_error_and_records_no_map_refusal() -> R {
        let (dir, mut core, mut queue, new) = setup("base")?;
        fs::write(dir.join(MAP), new)?;
        let tree = CheckedTree::read(&dir, Path::new(MAP))?;
        let refused = admit_checked(&mut core, "demo", &mut queue, &check("other"), true, &tree);
        assert!(matches!(
            refused,
            Err(MergeAdmitError::Refused(MapAdmitError::Queue(AdmitError::StaleBase)))
        ));
        assert!(refusals(&core).is_empty());
        Ok(())
    }

    #[test]
    fn a_queue_left_of_another_project_with_the_same_unit_id_is_not_mixed_in() -> R {
        let (dir, mut core, mut queue, _) = setup("twoprojects")?;
        let data = json!({});
        core.record(draft_in("other", "queue_left", Role::Program, Some("U-1"), data))?;
        let tree = CheckedTree::read(&dir, Path::new(MAP))?;
        let demo = admit_checked(&mut core, "demo", &mut queue, &check("m0"), true, &tree);
        assert!(matches!(demo, Err(MergeAdmitError::Refused(_))));
        let other = admit_checked(&mut core, "other", &mut queue, &check("m0"), true, &tree);
        assert!(matches!(other, Err(MergeAdmitError::LeftQueue(unit)) if unit == "U-1"));
        Ok(())
    }
}
