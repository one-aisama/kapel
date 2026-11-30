//! Build loop: enters every plan unit in the list (R-091).

use crate::status::{MoveRecordError, record_move};
use kapel_core::core::Core;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile};
use std::collections::HashMap;

fn statuses(core: &Core) -> HashMap<String, UnitStatus> {
    core.units()
        .into_iter()
        .filter_map(|u| Some((u.id, u.status?)))
        .collect()
}

/// Puts every plan unit that has no status in the journal into the list, in plan order (R-091).
pub fn enlist(core: &mut Core, plan: &PlanFile) -> Result<(), MoveRecordError> {
    let known = statuses(core);
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    for u in plan.units.iter().filter(|u| !known.contains_key(&u.id)) {
        record_move(core, &u.id, UnitStatus::InList, Role::Program, &proof)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_plan::parse_plan;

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
        files = ["b.rs"]
        size = 50
        check = "cargo test"
        what = "w"
        deps = ["U-1"]
    "#;

    #[test]
    fn enlisting_records_each_plan_unit_once() {
        let dir = TestDir::new("pick", "enlist").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let plan = parse_plan(PLAN).unwrap();
        let opened = core.events_after(0).len();
        enlist(&mut core, &plan).unwrap();
        let moved: Vec<_> = core.events_after(0)[opened..]
            .iter()
            .map(|r| r.event().unit.as_deref())
            .collect();
        assert_eq!(moved, [Some("U-1"), Some("U-2")]);
        assert_eq!(statuses(&core)["U-1"], UnitStatus::InList);
        assert_eq!(statuses(&core)["U-2"], UnitStatus::InList);
        let before = core.events_after(0).len();
        enlist(&mut core, &plan).unwrap();
        assert_eq!(core.events_after(0).len(), before);
    }
}
