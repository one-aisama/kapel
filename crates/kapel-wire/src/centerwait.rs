//! The center makes a unit wait for other units: the decision and its plan change (R-031).

use crate::centerapply::{ApplyError, record_decision};
use crate::centercase::{Case, dead_deps};
use crate::centerplan::with_cuts;
use crate::fixplan::with_fixes;
use crate::linestart::open_run;
use crate::outcomeview::with_outcomes;
use crate::pick::statuses;
use crate::plan::record_plan_change;
use crate::status::record_move_in;
use kapel_core::core::Core;
use kapel_journal::State;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile, topological_order};
use serde_json::json;

/// Records that the unit of the case waits for the units of `after`, in one batch; a refusal records nothing.
/// A halted unit goes back in the list; a running unit with an open run stays running.
pub fn apply_wait(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    after: &[String],
    reason: &str,
) -> Result<(), ApplyError> {
    let unit = case.unit.as_str();
    let refused = |why: String| Err(ApplyError::Refused(why));
    let view = with_fixes(plan, core.events_after(0), project);
    let find = |id: &str| view.units.iter().find(|u| u.id == id);
    let Some(item) = find(unit).map(|u| u.item.clone()) else {
        return refused(format!("unit {unit} is not in the plan"));
    };
    if after.is_empty() {
        return refused("a wait names at least one unit".to_string());
    }
    let known = statuses(core, project);
    for dep in after {
        if dep == unit {
            return refused(format!("unit {unit} cannot wait for itself"));
        }
        if find(dep).is_none() {
            return refused(format!("unit {dep} is not in the plan"));
        }
        if known.get(dep) == Some(&UnitStatus::Dropped) {
            return refused(format!("unit {dep} is dropped"));
        }
        if matches!(known.get(dep), Some(UnitStatus::Done | UnitStatus::Merged)) {
            let why = "its work is on main, so a wait changes nothing; cut the unit, withdraw it or ask";
            return refused(format!("unit {dep} is done: {why}"));
        }
    }
    core.batch(|core| {
        let data = json!({"outcome": "wait", "after": after, "reason": reason});
        record_decision(core, project, session, case, data)?;
        let waiting = with_fixes(plan, core.events_after(0), project);
        if topological_order(&waiting).is_none() {
            return refused(format!("the wait of unit {unit} makes a dependency cycle"));
        }
        let affects = kapel_plan::affects(&waiting, unit);
        let parent = std::slice::from_ref(&item);
        let changed = record_plan_change(core, project, "changed", unit, parent, Role::Center, reason, &affects);
        changed.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        back_in_list(core, project, unit)
    })
}

/// Records that the unit of a dependency_dropped case no longer depends on `deps`, in one batch; each must be a
/// dead dependency of the unit, else nothing is recorded.
pub fn apply_undepend(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    deps: &[String],
    reason: &str,
) -> Result<(), ApplyError> {
    let unit = case.unit.as_str();
    let events = core.events_after(0);
    let view = with_outcomes(&with_cuts(plan, events, project), events, project);
    let state = State::from_events(events);
    let dead = dead_deps(&state, events, project, &view, unit);
    if deps.is_empty() {
        return Err(ApplyError::Refused("an undepend names at least one unit".to_string()));
    }
    if let Some(dep) = deps.iter().find(|dep| !dead.iter().any(|(id, _, _)| id == *dep)) {
        return Err(ApplyError::Refused(format!(
            "{dep} is not a dead dependency of unit {unit}"
        )));
    }
    let Some(item) = view.units.iter().find(|u| u.id == unit).map(|u| u.item.clone()) else {
        return Err(ApplyError::Refused(format!("unit {unit} is not in the plan")));
    };
    core.batch(|core| {
        let data = json!({"outcome": "undepend", "deps": deps, "reason": reason});
        record_decision(core, project, session, case, data)?;
        let affects = kapel_plan::affects(&view, unit);
        let parent = std::slice::from_ref(&item);
        let changed = record_plan_change(core, project, "changed", unit, parent, Role::Center, reason, &affects);
        changed.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        Ok(())
    })
}

/// Moves a halted unit back in the list, over the statuses the move rules require.
fn back_in_list(core: &mut Core, project: &str, unit: &str) -> Result<(), ApplyError> {
    use UnitStatus::{AtGate, InList, Running, Stuck, WaitsAnswer};
    let path: &[UnitStatus] = match statuses(core, project).get(unit) {
        Some(Stuck) => &[InList],
        Some(AtGate) => &[Stuck, InList],
        Some(WaitsAnswer) => &[Running, Stuck, InList],
        Some(Running) if open_run(core.events_after(0), project, unit).is_none() => &[Stuck, InList],
        _ => &[],
    };
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    for to in path {
        let moved = record_move_in(core, project, unit, *to, Role::Program, &proof);
        moved.map_err(|e| ApplyError::Failed(e.to_string()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centercase::CaseKind;
    use crate::pick::enlist;
    use crate::runevents::record_run_started;
    use crate::testdir::TestDir;
    use kapel_plan::{parse_plan, ready_units};
    use kapel_runs::run::RunId;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    /// A core with the units A, B (after A), C and the dropped D in the list, their plan and the case of `unit`.
    fn setup(name: &str, unit: &str) -> R<(TestDir, Core, PlanFile, Case)> {
        let dir = TestDir::new("centerwait", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let entry =
            |(id, deps)| format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\ndeps={deps}\nfiles=[]\nsize=1\nwhat='w'\n");
        let units = [("A", "[]"), ("B", "['A']"), ("C", "[]"), ("D", "[]")].map(entry);
        let plan = parse_plan(&format!("wave=1\n{}", units.concat())).map_err(|e| format!("{e:?}"))?;
        enlist(&mut core, "web", &plan).map_err(|e| format!("{e:?}"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        record_move_in(&mut core, "web", "D", UnitStatus::Dropped, Role::Center, &proof)
            .map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: unit.to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        Ok((dir, core, plan, case))
    }

    #[test]
    fn a_bad_wait_is_refused_and_nothing_is_recorded() -> R {
        let bad: [(&str, &[&str], &str); 5] = [
            ("C", &[], "at least one"),
            ("C", &["A", "C"], "itself"),
            ("C", &["Z"], "not in the plan"),
            ("C", &["D"], "dropped"),
            ("A", &["B"], "cycle"),
        ];
        for (unit, after, why) in bad {
            let (_dir, mut core, plan, case) = setup(why, unit)?;
            let before = core.events_after(0).len();
            let after: Vec<String> = after.iter().map(ToString::to_string).collect();
            let result = apply_wait(&mut core, "web", "s-1", &plan, &case, &after, "later");
            assert!(
                matches!(&result, Err(ApplyError::Refused(r)) if r.contains(why)),
                "{result:?}"
            );
            assert_eq!(core.events_after(0).len(), before, "{why}");
        }
        Ok(())
    }

    #[test]
    fn a_wait_on_a_done_or_merged_unit_is_refused_and_the_unit_stays_stuck() -> R {
        use UnitStatus::{AtGate, InMergeQueue, Merged, Running, Stuck};
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        for last in [UnitStatus::Done, Merged] {
            let (_dir, mut core, plan, case) = setup("done", "C")?;
            for (id, to) in [("C", Running), ("C", Stuck)] {
                record_move_in(&mut core, "web", id, to, Role::Program, &proof).map_err(|e| e.to_string())?;
            }
            let path = [Running, AtGate, InMergeQueue, Merged, last];
            for to in path.iter().take(if last == Merged { 4 } else { 5 }) {
                record_move_in(&mut core, "web", "A", *to, Role::Program, &proof).map_err(|e| e.to_string())?;
            }
            let before = core.events_after(0).len();
            let after = ["A".to_string()];
            let result = apply_wait(&mut core, "web", "s-1", &plan, &case, &after, "later");
            assert!(
                matches!(&result, Err(ApplyError::Refused(r)) if r.contains("unit A is done: its work is on main")),
                "{result:?}"
            );
            assert_eq!(core.events_after(0).len(), before);
            assert_eq!(statuses(&core, "web").get("C"), Some(&Stuck));
        }
        Ok(())
    }

    #[test]
    fn a_wait_holds_the_unit_and_is_recorded_with_its_plan_change() -> R {
        let (_dir, mut core, plan, case) = setup("hold", "C")?;
        assert!(ready_units(&plan, &statuses(&core, "web")).contains(&"C"));
        let before = core.events_after(0).len();
        let after = ["A".to_string()];
        apply_wait(&mut core, "web", "s-1", &plan, &case, &after, "later").map_err(|e| e.to_string())?;
        let new: Vec<_> = core.events_after(0).iter().skip(before).map(|r| r.event()).collect();
        let kinds: Vec<_> = new.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["center_decision", "plan_change"]);
        let want = json!({"outcome": "wait", "after": ["A"], "reason": "later", "case": case.kind.name()});
        assert_eq!(new[0].data, Some(want));
        let view = with_fixes(&plan, core.events_after(0), "web");
        assert!(!ready_units(&view, &statuses(&core, "web")).contains(&"C"));
        Ok(())
    }

    #[test]
    fn a_wait_puts_a_halted_unit_back_in_the_list() -> R {
        use UnitStatus::{AtGate, InList, Running, Stuck, WaitsAnswer};
        let cases: [(&str, &[UnitStatus], bool, UnitStatus); 5] = [
            ("stuck", &[Running, Stuck], false, InList),
            ("gate", &[Running, AtGate], false, InList),
            ("answer", &[Running, WaitsAnswer], false, InList),
            ("idle", &[Running], false, InList),
            ("open", &[Running], true, Running),
        ];
        for (name, path, open, want) in cases {
            let (_dir, mut core, plan, case) = setup(name, "C")?;
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            for to in path {
                record_move_in(&mut core, "web", "C", *to, Role::Program, &proof).map_err(|e| e.to_string())?;
            }
            if open {
                record_run_started(&mut core, "web", RunId(1), "C", "dev-a")?;
            }
            let after = ["A".to_string()];
            apply_wait(&mut core, "web", "s-1", &plan, &case, &after, "later").map_err(|e| e.to_string())?;
            assert_eq!(statuses(&core, "web").get("C"), Some(&want), "{name}");
        }
        Ok(())
    }
}
