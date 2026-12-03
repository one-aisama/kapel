//! The center's cut of a unit into finer ones, carried out in the journal (R-035, R-043, R-048, R-031).

use crate::centeranswer::{Part, check_cut};
use crate::centerapply::{ApplyError, record_decision};
use crate::centercase::Case;
use crate::plan::record_plan_change;
use crate::status::record_move_in;
use crate::unitcounter::counter_settings;
use kapel_core::core::Core;
use kapel_journal::{Recorded, State};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile};
use serde_json::json;

/// Records the cut of the case's unit, drops the unit and records the plan changes, in one batch.
pub fn apply_cut(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    reason: &str,
    parts: &[Part],
) -> Result<(), ApplyError> {
    check_cut(parts, plan.settings.cut_target_lines).map_err(ApplyError::Refused)?;
    core.batch(|core| {
        let unit = case.unit.as_str();
        let Some(old) = plan.units.iter().find(|u| u.id == unit) else {
            return Err(ApplyError::Refused(format!("unit {unit} is not in the plan")));
        };
        let ids: Vec<String> = (1..=parts.len()).map(|n| format!("{unit}-{n}")).collect();
        let state = State::from_events(core.events_after(0));
        let taken = |id: &&String| plan.units.iter().any(|u| u.id == **id) || state.status_in(project, id).is_some();
        if let Some(id) = ids.iter().find(taken) {
            return Err(ApplyError::Refused(format!("the part id {id} is already taken")));
        }
        let settings = counter_settings(core.events_after(0), project);
        let limit = settings
            .map_err(|e| ApplyError::Failed(format!("{e:?}")))?
            .cuts_before_stuck;
        if cuts_in_a_row(core.events_after(0), project, unit) >= limit as usize {
            let reason = format!("unit {unit} comes from {limit} cuts in a row: ask the owner or withdraw it");
            return Err(ApplyError::Refused(reason));
        }
        let data = json!({"outcome": "cut", "reason": reason, "ids": ids, "parts": parts});
        record_decision(core, project, session, case, data)?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let moved = record_move_in(core, project, unit, UnitStatus::Dropped, Role::Center, &proof);
        moved.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        let parent = [old.item.clone()];
        let removed = kapel_plan::affects(plan, unit);
        let from = [old.item.clone(), unit.to_string()];
        let added = ids.iter().map(|id| ("added", id.as_str(), from.as_slice()));
        for (change, id, affects) in std::iter::once(("removed", unit, removed.as_slice())).chain(added) {
            let changed = record_plan_change(core, project, change, id, &parent, Role::Center, reason, affects);
            changed.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        }
        Ok(())
    })
}

/// How many of the project's cuts in a row led to the unit.
pub(crate) fn cuts_in_a_row<'a>(events: &'a [Recorded], project: &str, mut unit: &'a str) -> usize {
    let mut count = 0;
    // A cut is older than the cuts of its parts, so one pass from the newest event finds the line.
    let newest_first = events.iter().rev().map(Recorded::event);
    for event in newest_first.filter(|e| e.kind == "center_decision" && e.project == project) {
        let cut = event.data.as_ref().filter(|d| d["outcome"] == "cut");
        let ids = cut.and_then(|d| d["ids"].as_array());
        if let Some(from) = &event.unit
            && ids.is_some_and(|ids| ids.iter().any(|id| id == unit))
        {
            (unit, count) = (from, count + 1);
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centeranswer::{Decision, parse_decision};
    use crate::centercase::CaseKind;
    use crate::centerplan::with_cuts;
    use crate::settingslog::change_setting;
    use crate::testdir::TestDir;
    use UnitStatus::{Dropped, InList, Running, Stuck};
    use kapel_metrics::settings::Settings;
    use kapel_plan::parse_plan;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    /// A journal where the plan's unit U-1 is stuck.
    fn journal(name: &str) -> R<(TestDir, Core, PlanFile)> {
        let dir = TestDir::new("centercutapply", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        make_stuck(&mut core, "U-1")?;
        Ok((dir, core, parse_plan(PLAN).map_err(|e| format!("{e:?}"))?))
    }

    fn make_stuck(core: &mut Core, unit: &str) -> R {
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [InList, Running, Stuck] {
            record_move_in(core, "web", unit, to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        Ok(())
    }

    /// Cuts `unit` of the plan as it stands into two parts of the given size.
    fn cut(core: &mut Core, plan: &PlanFile, unit: &str, size: u32) -> Result<(), ApplyError> {
        let view = with_cuts(plan, core.events_after(0), "web");
        let (unit, kind) = (unit.to_string(), CaseKind::Stuck);
        let case = Case { unit, kind, seq: 1 };
        let part = Part {
            title: "t".to_string(),
            what: "w".to_string(),
            files: vec!["a.rs".to_string()],
            size,
            check: "c".to_string(),
            needs: None,
        };
        apply_cut(core, "web", "s-1", &view, &case, "r", &[part.clone(), part])
    }

    #[test]
    fn a_stuck_unit_is_cut_into_two() -> R {
        let (_dir, mut core, plan) = journal("two")?;
        let before = core.events_after(0).len();
        assert_eq!(cut(&mut core, &plan, "U-1", 1), Ok(()));
        let state = State::from_events(core.events_after(0));
        assert_eq!(state.status_in("web", "U-1"), Some(Dropped));
        let new: Vec<_> = core.events_after(0).iter().skip(before).map(Recorded::event).collect();
        let kinds: Vec<&str> = new.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds[..2], ["center_decision", "stuck_analysis"]);
        assert_eq!(kinds.len(), 6);
        assert!(new.iter().all(|e| e.who.role == Role::Center));
        let changes: Vec<_> = new[3..].iter().filter_map(|e| e.data.clone()).collect();
        let old = ("removed", "U-1", json!(["P"]));
        let part = |id| ("added", id, json!(["P", "U-1"]));
        let want = [old, part("U-1-1"), part("U-1-2")].map(
            |(change, item, affects)| json!({"change": change, "item": item, "parent": ["P"], "why": "r", "affects": affects}),
        );
        assert_eq!(changes, want);
        Ok(())
    }

    #[test]
    fn the_needs_of_an_answered_cut_reach_the_units_also_after_replay() -> R {
        let (dir, mut core, plan) = journal("needs")?;
        let text = concat!(
            "DECISION: cut\n",
            r#"{"reason":"r","parts":[{"title":"a","what":"w","files":["a.rs"],"size":1,"check":"c","#,
            r#""needs":"{\"os\":\"windows\"}"},"#,
            r#"{"title":"b","what":"w","files":["b.rs"],"size":1,"check":"c"}]}"#
        );
        let Decision::Cut { reason, parts } = parse_decision(text)? else {
            return Err("not a cut".into());
        };
        let (unit, kind) = ("U-1".to_string(), CaseKind::Stuck);
        let case = Case { unit, kind, seq: 1 };
        apply_cut(&mut core, "web", "s-1", &plan, &case, &reason, &parts).map_err(|e| format!("{e:?}"))?;
        let want = [Some(r#"{"os":"windows"}"#), None];
        let needs = |core: &Core| {
            let view = with_cuts(&plan, core.events_after(0), "web");
            view.units.into_iter().map(|u| u.needs).collect::<Vec<_>>()
        };
        assert_eq!(needs(&core), want.map(|n| n.map(str::to_string)));
        drop(core);
        let replayed = Core::open(&dir.join("j.jsonl"))?;
        assert_eq!(needs(&replayed), want.map(|n| n.map(str::to_string)));
        Ok(())
    }

    fn refused(core: &mut Core, plan: &PlanFile, unit: &str, size: u32, why: &str) {
        let before = core.events_after(0).len();
        let got = cut(core, plan, unit, size);
        assert!(
            matches!(&got, Err(ApplyError::Refused(r)) if r.contains(why)),
            "{got:?}"
        );
        assert_eq!(core.events_after(0).len(), before);
    }

    #[test]
    fn a_big_part_a_taken_id_and_a_third_cut_in_line_are_refused_with_nothing_recorded() -> R {
        let (_dir, mut core, plan) = journal("refused")?;
        let big = plan.settings.cut_target_lines + 1;
        refused(&mut core, &plan, "U-1", big, "part 0");
        assert_eq!(cut(&mut core, &plan, "U-1", 1), Ok(()));
        make_stuck(&mut core, "U-1-1")?;
        assert_eq!(cut(&mut core, &plan, "U-1-1", 1), Ok(()));
        make_stuck(&mut core, "U-1-1-1")?;
        refused(&mut core, &plan, "U-1-1-1", 1, "ask the owner or withdraw");
        make_stuck(&mut core, "U-1-2-2")?;
        refused(&mut core, &plan, "U-1-2", 1, "U-1-2-2 is already");
        Ok(())
    }

    #[test]
    fn the_journaled_setting_moves_the_limit_of_cuts_in_a_row() -> R {
        let (_dir, mut core, plan) = journal("setting")?;
        let mut settings = Settings::default();
        change_setting(&mut core, &mut settings, "web", "cuts_before_stuck", 1, "owner", "w", 1)?;
        assert_eq!(cut(&mut core, &plan, "U-1", 1), Ok(()));
        make_stuck(&mut core, "U-1-1")?;
        refused(&mut core, &plan, "U-1-1", 1, "comes from 1 cuts in a row");
        Ok(())
    }
}
