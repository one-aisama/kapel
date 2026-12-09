//! Task list: which plan units are ready, blocked, waiting for a place or active (R-038).

use crate::PlanFile;
use kapel_model::UnitStatus;
use std::collections::HashMap;

/// State of one unit in the task list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskState {
    Ready,
    /// The unfinished dependencies, in the unit's deps order.
    BlockedByDeps(Vec<String>),
    /// First conflicting file in list order and the unit that holds it (R-038).
    WaitsForPlace {
        file: String,
        held_by: String,
    },
    /// Ready, but the cap on ready units is reached; it still claims its files.
    WaitsForCapacity,
    /// Past `InList` and `WaitsSlot` and not final; `Stuck`, `RolledBack` and `Merged` count as active (chosen: they still need attention or a final status).
    Active,
    /// `Done` or `Dropped`.
    Final,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEntry {
    pub unit: String,
    pub state: TaskState,
}

fn holds_files(s: UnitStatus) -> bool {
    matches!(s, UnitStatus::Running | UnitStatus::AtGate | UnitStatus::InMergeQueue)
}

/// Task list in plan file order; a unit missing from `statuses` is `InList`, and `WaitsSlot` counts like `InList`.
/// Of two ready units sharing a file the earlier one is `Ready`, the later waits for a place.
/// `limit` caps `Ready` entries; the extra ones become `WaitsForCapacity` and still claim their files.
pub fn task_list(plan: &PlanFile, statuses: &HashMap<String, UnitStatus>, limit: Option<usize>) -> Vec<TaskEntry> {
    let status = |id: &str| statuses.get(id).copied().unwrap_or(UnitStatus::InList);
    let mut claimed: Vec<(&str, &str)> = plan
        .units
        .iter()
        .filter(|u| holds_files(status(&u.id)))
        .flat_map(|u| u.files.iter().map(|f| (f.as_str(), u.id.as_str())))
        .collect();
    let mut out = Vec::new();
    let mut ready = 0usize;
    for u in &plan.units {
        let state = match status(&u.id) {
            UnitStatus::Done | UnitStatus::Dropped => TaskState::Final,
            UnitStatus::InList | UnitStatus::WaitsSlot => {
                let deps = u.deps.iter();
                let open: Vec<String> = deps.filter(|d| status(d) != UnitStatus::Done).cloned().collect();
                let clash = u.files.iter().find_map(|f| {
                    let (_, by) = claimed.iter().find(|(c, by)| c == f && *by != u.id)?;
                    Some(TaskState::WaitsForPlace {
                        file: f.clone(),
                        held_by: by.to_string(),
                    })
                });
                if !open.is_empty() {
                    TaskState::BlockedByDeps(open)
                } else if let Some(wait) = clash {
                    wait
                } else {
                    claimed.extend(u.files.iter().map(|f| (f.as_str(), u.id.as_str())));
                    ready += 1;
                    if limit.is_some_and(|l| ready > l) {
                        TaskState::WaitsForCapacity
                    } else {
                        TaskState::Ready
                    }
                }
            }
            _ => TaskState::Active,
        };
        out.push(TaskEntry {
            unit: u.id.clone(),
            state,
        });
    }
    out
}

/// Ids of the units that are `Ready`, in plan order.
pub fn ready_units<'a>(plan: &'a PlanFile, statuses: &HashMap<String, UnitStatus>) -> Vec<&'a str> {
    let list = task_list(plan, statuses, None);
    let ready = plan.units.iter().zip(list);
    ready
        .filter(|(_, e)| e.state == TaskState::Ready)
        .map(|(u, _)| u.id.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CutKind, Settings, Unit};

    fn unit(id: &str, deps: &[&str], files: &[&str]) -> Unit {
        let own = |s: &[&str]| s.iter().map(|x| x.to_string()).collect();
        Unit {
            id: id.into(),
            item: "P-1".into(),
            title: String::new(),
            deps: own(deps),
            files: own(files),
            size: 1,
            check: String::new(),
            what: String::new(),
            cut: CutKind::Vertical,
            contract: None,
            size_limit: None,
            needs: None,
            kind: None,
            change: None,
            change_group: None,
            requirements: vec![],
        }
    }

    fn plan_of(units: Vec<Unit>) -> PlanFile {
        PlanFile {
            wave: 1,
            settings: Settings::default(),
            items: vec![],
            units,
        }
    }

    fn states_with(units: Vec<Unit>, st: &[(&str, UnitStatus)], limit: Option<usize>) -> Vec<TaskState> {
        let map = st.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        task_list(&plan_of(units), &map, limit)
            .into_iter()
            .map(|e| e.state)
            .collect()
    }

    fn states(units: Vec<Unit>, st: &[(&str, UnitStatus)]) -> Vec<TaskState> {
        states_with(units, st, None)
    }

    #[test]
    fn independent_units_are_ready() {
        let got = states(vec![unit("U-1", &[], &["a"]), unit("U-2", &[], &["b"])], &[]);
        assert_eq!(got, [TaskState::Ready, TaskState::Ready]);
    }

    #[test]
    fn dependent_unit_is_blocked_until_dep_done() {
        let units = || vec![unit("U-1", &[], &["a"]), unit("U-2", &["U-1"], &["b"])];
        assert_eq!(states(units(), &[])[1], TaskState::BlockedByDeps(vec!["U-1".into()]));
        let got = states(units(), &[("U-1", UnitStatus::Done)]);
        assert_eq!(got, [TaskState::Final, TaskState::Ready]);
    }

    #[test]
    fn running_unit_holds_its_file() {
        let units = vec![unit("U-1", &[], &["a", "b"]), unit("U-2", &[], &["c", "b", "a"])];
        let got = states(units, &[("U-1", UnitStatus::Running), ("U-9", UnitStatus::Done)]);
        assert_eq!(got[0], TaskState::Active);
        assert_eq!(
            got[1],
            TaskState::WaitsForPlace {
                file: "b".into(),
                held_by: "U-1".into()
            }
        );
    }

    #[test]
    fn shared_file_gives_one_ready_one_waiting() {
        let got = states(vec![unit("U-1", &[], &["a"]), unit("U-2", &[], &["a"])], &[]);
        assert_eq!(got[0], TaskState::Ready);
        assert_eq!(
            got[1],
            TaskState::WaitsForPlace {
                file: "a".into(),
                held_by: "U-1".into()
            }
        );
    }

    #[test]
    fn stuck_is_active_and_unknown_ids_are_ignored() {
        let got = states(
            vec![unit("U-1", &[], &[])],
            &[("U-1", UnitStatus::Stuck), ("U-77", UnitStatus::Running)],
        );
        assert_eq!(got, [TaskState::Active]);
        let plan = plan_of(vec![unit("U-1", &[], &[]), unit("U-2", &["U-1"], &[])]);
        assert_eq!(ready_units(&plan, &HashMap::new()), ["U-1"]);
    }

    #[test]
    fn limit_makes_extra_ready_units_wait_for_capacity() {
        let units = || vec![unit("U-1", &[], &["a"]), unit("U-2", &[], &["b"])];
        let got = states_with(units(), &[], Some(1));
        assert_eq!(got, [TaskState::Ready, TaskState::WaitsForCapacity]);
        assert_eq!(
            states_with(units(), &[], Some(0)),
            [TaskState::WaitsForCapacity, TaskState::WaitsForCapacity]
        );
        assert_eq!(states_with(units(), &[], Some(2)), [TaskState::Ready, TaskState::Ready]);
    }

    #[test]
    fn capacity_waiting_unit_still_claims_files() {
        let units = vec![
            unit("U-1", &[], &["a"]),
            unit("U-2", &[], &["b"]),
            unit("U-3", &[], &["b"]),
        ];
        let got = states_with(units, &[], Some(1));
        let held = TaskState::WaitsForPlace {
            file: "b".into(),
            held_by: "U-2".into(),
        };
        assert_eq!(got, [TaskState::Ready, TaskState::WaitsForCapacity, held]);
    }

    #[test]
    fn stuck_is_active_under_a_limit() {
        let got = states_with(vec![unit("U-1", &[], &["a"])], &[("U-1", UnitStatus::Stuck)], Some(0));
        assert_eq!(got, [TaskState::Active]);
    }

    #[test]
    fn gate_and_merge_queue_hold_files_and_blocked_unit_does_not() {
        for held in [UnitStatus::AtGate, UnitStatus::InMergeQueue] {
            let got = states(
                vec![unit("U-1", &[], &["a"]), unit("U-2", &[], &["a"])],
                &[("U-1", held)],
            );
            assert_eq!(got[0], TaskState::Active);
            assert!(matches!(&got[1], TaskState::WaitsForPlace { held_by, .. } if held_by == "U-1"));
        }
        let units = vec![unit("U-1", &["U-9"], &["a"]), unit("U-2", &[], &["a"])];
        let got = states(units, &[]);
        assert_eq!(got, [TaskState::BlockedByDeps(vec!["U-9".into()]), TaskState::Ready]);
    }

    #[test]
    fn waits_slot_unit_is_ready_when_free_and_claims_only_as_ready() {
        let st = [("U-1", UnitStatus::WaitsSlot)];
        let pair = || vec![unit("U-1", &[], &["a"]), unit("U-2", &[], &["a"])];
        let held = TaskState::WaitsForPlace {
            file: "a".into(),
            held_by: "U-1".into(),
        };
        assert_eq!(states(pair(), &st), [TaskState::Ready, held.clone()]);
        let got = states_with(pair(), &st, Some(0));
        assert_eq!(got, [TaskState::WaitsForCapacity, held]);
        // Blocked by a dependency, it claims no file.
        let units = vec![unit("U-1", &["U-9"], &["a"]), unit("U-2", &[], &["a"])];
        let got = states(units, &st);
        assert_eq!(got, [TaskState::BlockedByDeps(vec!["U-9".into()]), TaskState::Ready]);
        // An earlier ready unit holds the file first: it holds no claim before its turn.
        let got = states(pair(), &[("U-2", UnitStatus::WaitsSlot)]);
        let held = TaskState::WaitsForPlace {
            file: "a".into(),
            held_by: "U-1".into(),
        };
        assert_eq!(got, [TaskState::Ready, held]);
    }

    #[test]
    fn rolled_back_and_merged_are_active_dropped_is_final() {
        let units = vec![unit("U-1", &[], &[]), unit("U-2", &[], &[]), unit("U-3", &[], &[])];
        let st = [
            ("U-1", UnitStatus::RolledBack),
            ("U-2", UnitStatus::Merged),
            ("U-3", UnitStatus::Dropped),
        ];
        assert_eq!(
            states(units, &st),
            [TaskState::Active, TaskState::Active, TaskState::Final]
        );
    }
}
