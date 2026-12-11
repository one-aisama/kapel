//! The center's cut of a unit into finer ones, carried out in the journal (R-035, R-043, R-048, R-031).

use crate::centeranswer::{Part, check_cut};
use crate::centerapply::{ApplyError, check_folder, record_decision};
use crate::centercase::Case;
use crate::plan::record_plan_change;
use crate::status::record_move_in;
use crate::unitcounter::counter_settings;
use kapel_core::core::Core;
use kapel_journal::{Recorded, State};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile};
use serde_json::json;
use std::path::Path;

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
        let parts = resolved(parts, &old.check, check_folder(core, project).as_deref())?;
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

/// The parts with a blank check given the check of the cut unit; the first check that is no command refuses the cut.
fn resolved(parts: &[Part], unit_check: &str, folder: Option<&Path>) -> Result<Vec<Part>, ApplyError> {
    let mut out = parts.to_vec();
    for (n, part) in out.iter_mut().enumerate() {
        if part.check.trim().is_empty() {
            part.check = unit_check.to_string();
        }
        crate::checkcmd::startable_in(&part.check, folder)
            .map_err(|why| ApplyError::Refused(format!("part {n}: {why}")))?;
    }
    Ok(out)
}

/// How many of the project's cuts in a row led to the unit, since the owner's latest answer releasing it or a unit it was cut from.
pub(crate) fn cuts_in_a_row(events: &[Recorded], project: &str, unit: &str) -> usize {
    let line = cut_lineage(events, project, unit);
    // The answer is recorded outside the project, so it counts through the item of the project it answers.
    let mut items = Vec::new();
    let mut after = 0;
    for (at, event) in events.iter().map(Recorded::event).enumerate() {
        let data = event.data.clone().unwrap_or_default();
        if event.project == project && event.kind == "inbox_item_added" {
            items.push(data["id"].clone());
        }
        let freed = line.iter().any(|u| data["unit_to_release"] == *u);
        if event.kind == "inbox_item_answered" && freed && items.contains(&data["item_id"]) {
            after = at + 1;
        }
    }
    cut_lineage(&events[after..], project, unit).len() - 1
}

/// The unit itself and every unit of the project it was cut from, nearest first.
pub(crate) fn cut_lineage<'a>(events: &'a [Recorded], project: &str, mut unit: &'a str) -> Vec<&'a str> {
    let mut line = vec![unit];
    // A cut is older than the cuts of its parts, so one pass from the newest event finds the line.
    let newest_first = events.iter().rev().map(Recorded::event);
    for event in newest_first.filter(|e| e.kind == "center_decision" && e.project == project) {
        let cut = event.data.as_ref().filter(|d| d["outcome"] == "cut");
        let ids = cut.and_then(|d| d["ids"].as_array());
        if let Some(from) = &event.unit
            && ids.is_some_and(|ids| ids.iter().any(|id| id == unit))
        {
            unit = from;
            line.push(unit);
        }
    }
    line
}

/// Like `cut_lineage`, but also follows the units a compose decision added from the case of a unit.
pub(crate) fn breach_lineage<'a>(events: &'a [Recorded], project: &str, mut unit: &'a str) -> Vec<&'a str> {
    let mut line = vec![unit];
    // A compose is older than the cuts of its units, so one pass from the newest event finds the line.
    let newest_first = events.iter().rev().map(Recorded::event);
    for event in newest_first.filter(|e| e.kind == "center_decision" && e.project == project) {
        let made = event
            .data
            .as_ref()
            .filter(|d| d["outcome"] == "cut" || d["outcome"] == "compose");
        let ids = made.and_then(|d| d["ids"].as_array());
        if let Some(from) = &event.unit
            && ids.is_some_and(|ids| ids.iter().any(|id| id == unit))
        {
            unit = from;
            line.push(unit);
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::centeranswer::{Decision, parse_decision};
    use crate::centercase::CaseKind;
    use crate::centerplan::with_cuts;
    use crate::settingslog::change_setting;
    use crate::testdir::TestDir;
    use UnitStatus::{Dropped, InList, Running, Stuck};
    use kapel_journal::KAPEL_WIDE;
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
            check: "cargo test".to_string(),
            needs: None,
            kind: None,
            change: None,
            change_group: None,
            requirements: None,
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
            r#"{"reason":"r","parts":[{"title":"a","what":"w","files":["a.rs"],"size":1,"check":"cargo test","#,
            r#""needs":"{\"os\":\"windows\"}"},"#,
            r#"{"title":"b","what":"w","files":["b.rs"],"size":1,"check":"cargo test"}]}"#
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

    const PLAN_CHECKED: &str =
        "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\ncheck='cargo fmt'\n";

    fn cut_checks(core: &mut Core, plan: &PlanFile, checks: [&str; 2]) -> Result<(), ApplyError> {
        let view = with_cuts(plan, core.events_after(0), "web");
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 1,
        };
        let part = |check: &str| Part {
            title: "t".to_string(),
            what: "w".to_string(),
            files: vec!["a.rs".to_string()],
            size: 1,
            check: check.to_string(),
            needs: None,
            kind: None,
            change: None,
            change_group: None,
            requirements: None,
        };
        apply_cut(
            core,
            "web",
            "s-1",
            &view,
            &case,
            "r",
            &[part(checks[0]), part(checks[1])],
        )
    }

    #[test]
    fn a_part_without_a_check_gets_the_check_of_the_cut_unit() -> R {
        let (_dir, mut core, _) = journal("inherit")?;
        let plan = parse_plan(PLAN_CHECKED).map_err(|e| format!("{e:?}"))?;
        assert_eq!(cut_checks(&mut core, &plan, ["cargo test", " "]), Ok(()));
        let decision = core
            .events_after(0)
            .iter()
            .map(Recorded::event)
            .find(|e| e.kind == "center_decision");
        let data = decision.and_then(|e| e.data.clone()).ok_or("no decision")?;
        assert_eq!(data["parts"][1]["check"], "cargo fmt");
        let view = with_cuts(&plan, core.events_after(0), "web");
        let checks: Vec<_> = view.units.iter().map(|u| u.check.as_str()).collect();
        assert_eq!(checks, ["cargo test", "cargo fmt"]);
        Ok(())
    }

    #[test]
    fn a_prose_check_and_a_blank_one_without_a_unit_check_are_refused_with_nothing_recorded() -> R {
        let (_dir, mut core, plan) = journal("prose")?;
        let before = core.events_after(0).len();
        let prose = cut_checks(&mut core, &plan, ["cargo test", "the tests pass"]);
        assert!(
            matches!(&prose, Err(ApplyError::Refused(r)) if r.starts_with("part 1: ")),
            "{prose:?}"
        );
        let blank = cut_checks(&mut core, &plan, ["", "cargo test"]);
        assert!(
            matches!(&blank, Err(ApplyError::Refused(r)) if r.starts_with("part 0: ")),
            "{blank:?}"
        );
        assert_eq!(core.events_after(0).len(), before);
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

    #[test]
    fn an_answer_releasing_the_unit_restarts_its_count_of_cuts_in_a_row() -> R {
        let (_dir, mut core, plan) = journal("answer")?;
        let item = json!({"id": "I-1"});
        core.record(draft_in("web", "inbox_item_added", Role::Program, None, item))?;
        assert_eq!(cut(&mut core, &plan, "U-1", 1), Ok(()));
        make_stuck(&mut core, "U-1-1")?;
        assert_eq!(cut(&mut core, &plan, "U-1-1", 1), Ok(()));
        make_stuck(&mut core, "U-1-1-1")?;
        refused(&mut core, &plan, "U-1-1-1", 1, "ask the owner or withdraw");
        let other = json!({"item_id": "I-1", "unit_to_release": "U-9"});
        core.record(draft_in(KAPEL_WIDE, "inbox_item_answered", Role::Owner, None, other))?;
        refused(&mut core, &plan, "U-1-1-1", 1, "ask the owner or withdraw");
        let answer = json!({"item_id": "I-1", "unit_to_release": "U-1-1-1"});
        core.record(draft_in(KAPEL_WIDE, "inbox_item_answered", Role::Owner, None, answer))?;
        assert_eq!(cut(&mut core, &plan, "U-1-1-1", 1), Ok(()));
        make_stuck(&mut core, "U-1-1-1-1")?;
        assert_eq!(cut(&mut core, &plan, "U-1-1-1-1", 1), Ok(()));
        make_stuck(&mut core, "U-1-1-1-1-1")?;
        refused(&mut core, &plan, "U-1-1-1-1-1", 1, "ask the owner or withdraw");
        Ok(())
    }
}
