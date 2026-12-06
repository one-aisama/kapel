//! The center's composition of the units of a plan item, carried out in the journal (R-014, R-031).

use crate::centeranswer::{Part, check_cut};
use crate::centerapply::{ApplyError, record_decision};
use crate::centercase::{Case, CaseKind};
use crate::centerplan::with_cuts;
use crate::plan::record_plan_change;
use kapel_core::core::Core;
use kapel_journal::State;
use kapel_model::Role;
use kapel_plan::PlanFile;
use serde_json::json;

/// Records the units of the case's item and one plan change for each, in one batch.
pub fn apply_compose(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    units: &[Part],
) -> Result<(), ApplyError> {
    if case.kind != CaseKind::Uncomposed {
        let reason = format!("compose is only for an uncomposed case, not {}", case.kind.name());
        return Err(ApplyError::Refused(reason));
    }
    check_cut(units, plan.settings.cut_target_lines).map_err(ApplyError::Refused)?;
    for (n, unit) in units.iter().enumerate() {
        crate::checkcmd::startable(&unit.check).map_err(|why| ApplyError::Refused(format!("part {n}: {why}")))?;
    }
    let item = case.unit.as_str();
    let view = with_cuts(plan, core.events_after(0), project);
    if !view.items.iter().any(|i| i.id == item) {
        return Err(ApplyError::Refused(format!("item {item} is not in the plan")));
    }
    core.batch(|core| {
        let state = State::from_events(core.events_after(0));
        let free = |id: &String| !plan.units.iter().any(|u| u.id == *id) && state.status_in(project, id).is_none();
        let numbered = (1..).map(|n: u32| format!("{item}-{n}"));
        let ids: Vec<String> = numbered.filter(free).take(units.len()).collect();
        let data = json!({"outcome": "compose", "ids": ids, "parts": units});
        record_decision(core, project, session, case, data)?;
        let parent = [item.to_string()];
        let why = format!("compose the units of item {item}");
        for id in &ids {
            let changed = record_plan_change(core, project, "added", id, &parent, Role::Center, &why, &parent);
            changed.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_journal::Recorded;
    use kapel_model::UnitStatus::InList;
    use kapel_plan::{MoveProof, parse_plan};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    #[test]
    fn units_get_free_ids_and_refusals_record_nothing() -> R {
        let dir = TestDir::new("centercompose", "ids")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        record_move_in(&mut core, "web", "P-1-3", InList, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        let unit = "[[unit]]\nid='P-1-1'\nitem='P-1'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        let text = format!("wave=1\nitem=[{{id='P-1',title='t',wave=1}}]\n{unit}");
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let part = |size| Part {
            title: "t".to_string(),
            what: "w".to_string(),
            files: vec!["a.rs".to_string()],
            size,
            check: "cargo test".to_string(),
            needs: None,
        };
        let mut case = Case {
            unit: "P-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 0,
        };
        let before = core.events_after(0).len();
        let mut refused = |case: &Case, size, why: &str| {
            let got = apply_compose(&mut core, "web", "s-1", &plan, case, &[part(size)]);
            assert!(
                matches!(&got, Err(ApplyError::Refused(r)) if r.contains(why)),
                "{got:?}"
            );
        };
        refused(&case, 1, "only for an uncomposed case");
        case.kind = CaseKind::Uncomposed;
        refused(&case, plan.settings.cut_target_lines + 1, "part 0");
        case.unit = "P-2".to_string();
        refused(&case, 1, "item P-2 is not in the plan");
        case.unit = "P-1".to_string();
        let mut prose = part(1);
        prose.check = "Make sure the units work".to_string();
        let got = apply_compose(&mut core, "web", "s-1", &plan, &case, &[part(1), prose]);
        assert!(
            matches!(&got, Err(ApplyError::Refused(r)) if r.starts_with("part 1: ") && r.contains("`Make`")),
            "{got:?}"
        );
        assert_eq!(core.events_after(0).len(), before);
        let got = apply_compose(&mut core, "web", "s-1", &plan, &case, &[part(1), part(1)]);
        assert_eq!(got, Ok(()));
        let new: Vec<_> = core.events_after(0).iter().skip(before).map(Recorded::event).collect();
        assert!(new.iter().all(|e| e.who.role == Role::Center));
        let got: Vec<_> = new.iter().map(|e| (e.kind.as_str(), e.unit.as_deref())).collect();
        let change = |id| ("plan_change", Some(id));
        let want = [("center_decision", Some("P-1")), change("P-1-2"), change("P-1-4")];
        assert_eq!(got, want);
        let data = new[0].data.as_ref().ok_or("no data")?;
        assert_eq!(
            (&data["outcome"], &data["ids"]),
            (&json!("compose"), &json!(["P-1-2", "P-1-4"]))
        );
        let data = json!({"id": "G", "title": "gap"});
        core.record(draft_in("web", "plan_item_added", Role::Center, None, data))?;
        case.unit = "G".to_string();
        assert_eq!(apply_compose(&mut core, "web", "s-1", &plan, &case, &[part(1)]), Ok(()));
        Ok(())
    }
}
