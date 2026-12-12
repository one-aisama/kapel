//! A merge outcome moves the merged units to Merged and the failed one to RolledBack (R-041, R-075, R-099).

use crate::giveout::{GiveOutError, GiveOutInputs, give_out_next};
use crate::merge::{record_failure_by, record_merge_by};
use crate::pick::{statuses, waits_for_plan};
use crate::skeletongate::awaits_plan;
use crate::status::{MoveRecordError, record_move_in};
use kapel_core::core::Core;
use kapel_journal::State;
use kapel_merge::queue::{Admitted, Failed};
use kapel_metrics::settings::Settings;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile, UsageReading, check_move, ready_units};
use std::collections::HashMap;

/// Give-out result of each ready unit.
pub type GiveOuts = Vec<(String, Result<(), GiveOutError>)>;

const PROOF: MoveProof = MoveProof {
    merged: true,
    full_run_green: false,
};

/// Records the merged events, then moves every merged unit (in the merge queue) to Merged.
pub fn apply_merge(
    core: &mut Core,
    project: &str,
    adm: &Admitted,
    starters: &HashMap<String, String>,
) -> Result<(), MoveRecordError> {
    record_merge_by(core, project, adm, starters)?;
    for entry in &adm.merged {
        record_move_in(core, project, &entry.unit, UnitStatus::Merged, Role::Program, &PROOF)?;
    }
    Ok(())
}

/// Records merge_failed, then moves the removed unit to RolledBack when that move is legal from its status.
pub fn apply_merge_failure(
    core: &mut Core,
    project: &str,
    f: &Failed,
    starters: &HashMap<String, String>,
) -> Result<(), MoveRecordError> {
    record_failure_by(core, project, f, starters)?;
    let unit = &f.removed.unit;
    let current = State::from_events(core.events_after(0)).status_in(project, unit);
    if check_move(current, UnitStatus::RolledBack, Role::Program, &PROOF).is_ok() {
        record_move_in(core, project, unit, UnitStatus::RolledBack, Role::Program, &PROOF)?;
    }
    Ok(())
}

/// Moves a merged unit to Done, then gives out every unit that became ready; each give-out result is returned (R-091, R-044).
#[allow(clippy::too_many_arguments, reason = "the signature is fixed by the unit task")]
pub fn finish_and_give_out(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    unit_id: &str,
    full_run_green: bool,
    inputs: &GiveOutInputs,
    reading: UsageReading,
    settings: &Settings,
    running_subcenters: &[String],
) -> Result<GiveOuts, MoveRecordError> {
    let proof = MoveProof {
        merged: true,
        full_run_green,
    };
    record_move_in(core, project, unit_id, UnitStatus::Done, Role::Program, &proof)?;
    let statuses = statuses(core, project);
    let mut results = Vec::new();
    for id in ready_units(plan, &statuses) {
        if awaits_plan(project, core.events_after(0)) && waits_for_plan(plan, id) {
            continue;
        }
        let result = give_out_next(core, project, plan, id, inputs, reading, settings, running_subcenters);
        results.push((id.to_string(), result));
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mergetestmap::FreshMapTree;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use UnitStatus::{AtGate, InList, InMergeQueue, Running};
    use kapel_merge::mapqueue::admit_fresh_map;
    use kapel_merge::queue::{Check, Entry, Queue};

    type R = Result<(), MoveRecordError>;

    fn setup(
        name: &str,
        project: &str,
        steps: &[UnitStatus],
    ) -> Result<(TestDir, Core, Queue, Check), MoveRecordError> {
        let dir =
            TestDir::new("mergeapply", name).map_err(|e| kapel_core::core::CoreError::JournalFault(e.to_string()))?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let mut q = Queue::new("m0");
        for i in 1..=2 {
            let unit = format!("U-{i}");
            for s in steps {
                record_move_in(&mut core, project, &unit, *s, Role::Program, &PROOF)?;
            }
            let entry = Entry {
                unit,
                change: format!("c{i}"),
            };
            q.push(entry).map_err(|_| kapel_core::core::CoreError::SeqExhausted)?;
        }
        let check = Check {
            base: "m0".into(),
            stack: vec!["c1".into(), "c2".into()],
        };
        Ok((dir, core, q, check))
    }

    #[test]
    fn admitted_units_show_merged_and_events_keep_merge_order() -> R {
        let (_dir, mut core, mut q, check) = setup("ok", "p", &[InList, Running, AtGate, InMergeQueue])?;
        let adm = admit_fresh_map(&mut q, &check, true, &FreshMapTree)
            .map_err(|_| kapel_core::core::CoreError::SeqExhausted)?;
        apply_merge(&mut core, "p", &adm, &HashMap::new())?;
        let statuses: Vec<_> = core.units().iter().map(|u| u.status).collect();
        let merged: Vec<_> = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "merged")
            .map(|r| r.event().unit.clone())
            .collect();
        assert_eq!(statuses, vec![Some(UnitStatus::Merged); 2]);
        assert_eq!(merged, vec![Some("U-1".to_string()), Some("U-2".to_string())]);
        Ok(())
    }

    #[test]
    fn failure_rolls_back_the_removed_unit_and_records_merge_failed() -> R {
        let (_dir, mut core, mut q, check) = setup("fail", "p", &[InList, Running, AtGate, InMergeQueue])?;
        let adm = admit_fresh_map(&mut q, &check, true, &FreshMapTree)
            .map_err(|_| kapel_core::core::CoreError::SeqExhausted)?;
        apply_merge(&mut core, "p", &adm, &HashMap::new())?;
        let f = Failed {
            removed: adm.merged[1].clone(),
            recheck: vec![],
            counter_delta: 1,
        };
        apply_merge_failure(&mut core, "p", &f, &HashMap::new())?;
        let statuses: Vec<_> = core.units().iter().map(|u| u.status).collect();
        let failed = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "merge_failed")
            .count();
        assert_eq!(statuses, vec![Some(UnitStatus::Merged), Some(UnitStatus::RolledBack)]);
        assert_eq!(failed, 1);
        Ok(())
    }

    #[test]
    fn merge_outcome_events_and_moves_carry_the_given_project() -> R {
        let (_dir, mut core, mut q, check) = setup("project", "demo", &[InList, Running, AtGate, InMergeQueue])?;
        let adm = admit_fresh_map(&mut q, &check, true, &FreshMapTree)
            .map_err(|_| kapel_core::core::CoreError::SeqExhausted)?;
        let before = core.events_after(0).len();
        apply_merge(&mut core, "demo", &adm, &HashMap::new())?;
        let f = Failed {
            removed: adm.merged[1].clone(),
            recheck: vec![],
            counter_delta: 1,
        };
        apply_merge_failure(&mut core, "demo", &f, &HashMap::new())?;
        let written: Vec<_> = core
            .events_after(0)
            .iter()
            .skip(before)
            .map(|r| r.event().clone())
            .collect();
        let kinds: Vec<_> = written.iter().map(|e| e.kind.as_str()).collect();
        assert!(kinds.contains(&"merged") && kinds.contains(&"merge_failed") && kinds.contains(&"status"));
        assert!(written.iter().all(|e| e.project == "demo"));
        Ok(())
    }

    #[test]
    fn failure_of_a_queued_unit_keeps_it_queued_without_error() -> R {
        let (_dir, mut core, mut q, check) = setup("queued", "p", &[InList, Running, AtGate, InMergeQueue])?;
        let f = q
            .fail(&check, "c2")
            .map_err(|_| kapel_core::core::CoreError::SeqExhausted)?;
        let result = apply_merge_failure(&mut core, "p", &f, &HashMap::new());
        let events = core.events_after(0);
        let failed = events.iter().filter(|r| r.event().kind == "merge_failed").count();
        let rolled = events
            .iter()
            .any(|r| r.event().data.as_ref().is_some_and(|d| d["status"] == "rolled_back"));
        let status = core.units().iter().map(|u| u.status).next_back();
        result?;
        assert_eq!(failed, 1);
        assert!(!rolled);
        assert_eq!(status, Some(Some(InMergeQueue)));
        Ok(())
    }

    const PLAN: &str = "wave = 1\nitem = [{ id = \"P-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]\n\
        unit = [{ id = \"U-1\", item = \"P-1\", title = \"t\", files = [\"a.rs\"], size = 50, check = \"cargo test\", what = \"w\", deps = [] }, \
        { id = \"U-2\", item = \"P-1\", title = \"t\", files = [\"b.rs\"], size = 50, check = \"cargo test\", what = \"w\", deps = [\"U-1\"] }]";

    type Outcome = (
        Result<Vec<(String, bool)>, MoveRecordError>,
        Vec<Option<UnitStatus>>,
        usize,
    );

    fn finish(name: &str, green: bool, percent: u32) -> Result<Outcome, MoveRecordError> {
        let (_dir, mut core, _, _) = setup(name, "demo", &[InList])?;
        for s in [Running, AtGate, InMergeQueue, UnitStatus::Merged] {
            record_move_in(&mut core, "demo", "U-1", s, Role::Program, &PROOF)?;
        }
        let plan = kapel_plan::parse_plan(PLAN).map_err(|_| kapel_core::core::CoreError::SeqExhausted)?;
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let reading = UsageReading { percent };
        let done = finish_and_give_out(
            &mut core,
            "demo",
            &plan,
            "U-1",
            green,
            &inputs,
            reading,
            &Settings::default(),
            &[],
        );
        let done = done.map(|v| v.into_iter().map(|(id, r)| (id, r.is_ok())).collect());
        let statuses = core.units().iter().map(|u| u.status).collect();
        let stops = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "usage_stop")
            .count();
        Ok((done, statuses, stops))
    }

    #[test]
    fn a_done_unit_gives_out_its_ready_dependent() -> R {
        let (done, statuses, _) = finish("done", true, 10)?;
        assert_eq!(done?, vec![("U-2".to_string(), true)]);
        assert_eq!(statuses, vec![Some(UnitStatus::Done), Some(Running)]);
        Ok(())
    }

    #[test]
    fn without_a_green_full_run_the_unit_stays_merged_and_nothing_is_given_out() -> R {
        let (done, statuses, _) = finish("red", false, 10)?;
        assert!(done.is_err());
        assert_eq!(statuses, vec![Some(UnitStatus::Merged), Some(InList)]);
        Ok(())
    }

    #[test]
    fn usage_at_99_refuses_the_dependent_and_records_a_usage_stop() -> R {
        let (done, statuses, stops) = finish("usage", true, 99)?;
        assert_eq!(done?, vec![("U-2".to_string(), false)]);
        assert_eq!(statuses, vec![Some(UnitStatus::Done), Some(InList)]);
        assert_eq!(stops, 1);
        Ok(())
    }
}
