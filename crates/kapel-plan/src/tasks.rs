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
    /// Past `InList` and not final; `Stuck`, `RolledBack` and `Merged` count as active (chosen: they still need attention or a final status).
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

/// Task list in plan file order; a unit missing from `statuses` is `InList`.
/// Of two ready units sharing a file the earlier one is `Ready`, the later waits for a place.
pub fn task_list(plan: &PlanFile, statuses: &HashMap<String, UnitStatus>) -> Vec<TaskEntry> {
    let status = |id: &str| statuses.get(id).copied().unwrap_or(UnitStatus::InList);
    let mut claimed: Vec<(&str, &str)> = plan
        .units
        .iter()
        .filter(|u| holds_files(status(&u.id)))
        .flat_map(|u| u.files.iter().map(|f| (f.as_str(), u.id.as_str())))
        .collect();
    let mut out = Vec::new();
    for u in &plan.units {
        let state = match status(&u.id) {
            UnitStatus::Done | UnitStatus::Dropped => TaskState::Final,
            UnitStatus::InList => {
                let open: Vec<String> = u
                    .deps
                    .iter()
                    .filter(|d| status(d) != UnitStatus::Done)
                    .cloned()
                    .collect();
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
                    TaskState::Ready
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
    let ready = |e: &TaskEntry| e.state == TaskState::Ready;
    let ids: Vec<String> = task_list(plan, statuses).into_iter().filter(ready).map(|e| e.unit).collect();
    plan.units.iter().map(|u| u.id.as_str()).filter(|id| ids.iter().any(|i| i == id)).collect()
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
        }
    }

    fn states(units: Vec<Unit>, st: &[(&str, UnitStatus)]) -> Vec<TaskState> {
        let plan = PlanFile {
            wave: 1,
            settings: Settings::default(),
            items: vec![],
            units,
        };
        let map = st.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        task_list(&plan, &map).into_iter().map(|e| e.state).collect()
    }

    #[test]
    fn independent_units_are_ready() {
        let got = states(vec![unit("U-1", &[], &["a"]), unit("U-2", &[], &["b"])], &[]);
        assert_eq!(got, [TaskState::Ready, TaskState::Ready]);
    }

    #[test]
    fn dependent_unit_is_blocked_until_dep_done() {
        let units = || vec![unit("U-1", &[], &["a"]), unit("U-2", &["U-1"], &["b"])];
        assert_eq!(
            states(units(), &[])[1],
            TaskState::BlockedByDeps(vec!["U-1".into()])
        );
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
        let plan = PlanFile {
            wave: 1,
            settings: Settings::default(),
            items: vec![],
            units: vec![unit("U-1", &[], &[])],
        };
        assert_eq!(ready_units(&plan, &HashMap::new()), ["U-1"]);
    }
}
