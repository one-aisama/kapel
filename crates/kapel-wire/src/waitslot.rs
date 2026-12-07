//! Records in the journal which listed units wait for a slot (R-040).

use crate::pick::{enlist, statuses};
use crate::status::{MoveRecordError, record_move_in};
use kapel_core::core::Core;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile, TaskState, task_list};

/// Moves a listed unit that waits for a place or for capacity to `WaitsSlot`, and a `WaitsSlot` unit that
/// is ready or blocked by dependencies back to `InList`; records nothing when nothing changes (R-040).
pub fn sync(core: &mut Core, project: &str, plan: &PlanFile) -> Result<(), MoveRecordError> {
    let known = statuses(core, project);
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    for entry in task_list(plan, &known, None) {
        let to = match (known.get(&entry.unit), entry.state) {
            (Some(UnitStatus::InList), TaskState::WaitsForPlace { .. } | TaskState::WaitsForCapacity) => {
                UnitStatus::WaitsSlot
            }
            (Some(UnitStatus::WaitsSlot), TaskState::Ready | TaskState::BlockedByDeps(_)) => UnitStatus::InList,
            _ => continue,
        };
        record_move_in(core, project, &entry.unit, to, Role::Program, &proof)?;
    }
    Ok(())
}

/// For a start the device desk holds back: enlists the plan units that have no status and moves every ready unit
/// of the list to `WaitsSlot`; records nothing when nothing changes (R-039). [`sync`] puts them back.
pub fn hold(core: &mut Core, project: &str, plan: &PlanFile) -> Result<(), MoveRecordError> {
    enlist(core, project, plan)?;
    let known = statuses(core, project);
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    let ready = task_list(plan, &known, None)
        .into_iter()
        .filter(|e| e.state == TaskState::Ready && known.get(&e.unit) == Some(&UnitStatus::InList));
    for entry in ready {
        record_move_in(core, project, &entry.unit, UnitStatus::WaitsSlot, Role::Program, &proof)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::giveout::GiveOutInputs;
    use crate::pick::{LoopContext, give_out_ready};
    use crate::testdir::TestDir;
    use kapel_metrics::settings::Settings;
    use kapel_plan::{UsageReading, parse_plan};

    const PLAN: &str = r#"
        wave = 1
        item = [{ id = "P-1", title = "t", parent = ["R-1"], wave = 1 }]
        [[unit]]
        id = "U-1"
        item = "P-1"
        title = "t"
        files = ["a.rs"]
        size = 50
        check = "cargo test"
        what = "w"
        [[unit]]
        id = "U-2"
        item = "P-1"
        title = "t"
        files = ["a.rs"]
        size = 50
        check = "cargo test"
        what = "w"
    "#;

    #[test]
    fn a_unit_sharing_a_file_waits_for_a_slot_until_the_holder_is_done() {
        let dir = TestDir::new("waitslot", "shared").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let plan = parse_plan(PLAN).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let reading = UsageReading { percent: 10 };
        let first = give_out_ready(&mut core, &ctx, reading).unwrap();
        assert_eq!(first.unit.as_deref(), Some("U-1"));
        assert_eq!(statuses(&core, "demo")["U-2"], UnitStatus::WaitsSlot);
        let before = core.events_after(0).len();
        sync(&mut core, "demo", &plan).unwrap();
        assert_eq!(give_out_ready(&mut core, &ctx, reading).unwrap().unit, None);
        assert_eq!(core.events_after(0).len(), before);
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        use UnitStatus::{AtGate, Done, InMergeQueue, Merged};
        for to in [AtGate, InMergeQueue, Merged, Done] {
            record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).unwrap();
        }
        sync(&mut core, "demo", &plan).unwrap();
        assert_eq!(statuses(&core, "demo")["U-2"], UnitStatus::InList);
        let before = core.events_after(0).len();
        sync(&mut core, "demo", &plan).unwrap();
        assert_eq!(core.events_after(0).len(), before);
        let second = give_out_ready(&mut core, &ctx, reading).unwrap();
        assert_eq!(second.unit.as_deref(), Some("U-2"));
        assert_eq!(statuses(&core, "demo")["U-2"], UnitStatus::Running);
    }
}
