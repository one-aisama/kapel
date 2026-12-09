//! The cases a sub-center answers: which are its own, and what its answer does or escalates to the center (R-016).

use crate::base::draft_in;
use crate::buildloop::Signal;
use crate::centeranswer::{Decision, parse_decision};
use crate::centerapply::{ApplyError, apply_rework};
use crate::centercase::{Case, CaseKind};
use crate::centercutapply::apply_cut;
use crate::centergap::{record_gaps, split_gaps};
use crate::scripting::after_decision;
use crate::subcenterstart::live_scopes;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::PlanFile;
use serde_json::json;

const ESCALATION: &str = "subcenter_escalation";

/// The sub-center that answers the case: the live one of its unit's item; `None`: the case is the center's.
pub fn case_owner(core: &Core, project: &str, plan: &PlanFile, case: &Case) -> Option<String> {
    if case.kind == CaseKind::Answered || escalation(core.events_after(0), project, case).is_some() {
        return None;
    }
    let item = &plan.units.iter().find(|u| u.id == case.unit)?.item;
    let mut live = live_scopes(core, project).into_iter();
    live.find(|scope| scope.items.contains(item)).map(|scope| scope.owner)
}

/// The text with which a sub-center escalated the case, if it did.
pub(crate) fn escalation<'a>(events: &'a [Recorded], project: &str, case: &Case) -> Option<&'a str> {
    let mut back = events.iter().rev().map(Recorded::event);
    let found = back.find(|e| {
        e.kind == ESCALATION
            && e.project == project
            && e.unit.as_deref() == Some(case.unit.as_str())
            && e.cause == Some(case.seq)
    })?;
    found.data.as_ref()?.get("text")?.as_str()
}

/// Applies the rework or cut of the sub-center `owner`; anything else, refused or failed, goes to the center.
pub fn handle_subcenter_answer(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    owner: &str,
    case: &Case,
    is_error: bool,
    text: &str,
) -> Result<Vec<Signal>, CoreError> {
    let applied = (!is_error).then(|| apply(core, project, plan, owner, case, text));
    if let Some(Ok(signals)) = applied {
        // The decision already stands, so a failure here does not change the result.
        if let Err(e) = after_decision(core, project) {
            kapel_journal::corelog::line(format_args!("kapel: cannot count the decision on {}: {e}", case.unit));
        }
        return Ok(signals);
    }
    let data = json!({"text": text});
    let mut event = draft_in(project, ESCALATION, Role::Program, Some(&case.unit), data);
    event.who.session = Some(owner.to_string());
    event.cause = Some(case.seq);
    core.record(event)?;
    Ok(Vec::new())
}

fn apply(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    owner: &str,
    case: &Case,
    text: &str,
) -> Result<Vec<Signal>, ApplyError> {
    let (gaps, rest) = split_gaps(text).map_err(ApplyError::Refused)?;
    let decision = parse_decision(rest).map_err(ApplyError::Refused)?;
    record_gaps(core, project, owner, &gaps)?;
    // As for the center, a question, a no-rule and an uncomposed case accept neither of the two.
    let unit_case = !matches!(case.kind, CaseKind::Question | CaseKind::NoRule | CaseKind::Uncomposed);
    match decision {
        Decision::Rework { note, accepted } if unit_case => apply_rework(core, project, owner, case, &note, &accepted),
        Decision::Cut { reason, parts } if unit_case => {
            apply_cut(core, project, owner, plan, case, &reason, &parts).map(|()| Vec::new())
        }
        _ => Err(ApplyError::Refused("the decision is the center's".to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::centercase::open_cases;
    use crate::centerfacts::case_prompt;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_model::Role;
    use kapel_model::UnitStatus::{InList, Running, Stuck};
    use kapel_plan::{MoveProof, parse_plan};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    /// A journal with the live sub-center C-1 of item P, and a stuck case of its unit U-1.
    fn scoped(name: &str) -> R<(TestDir, Core, PlanFile, Case)> {
        let dir = TestDir::new("subcentercase", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let scope = json!({"owner": "C-1", "items": ["P"], "areas": []});
        core.record(draft_in("web", "subcenter_scope", Role::Program, None, scope))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let case = Case {
            unit: "U-1".to_string(),
            kind: CaseKind::Stuck,
            seq: 7,
        };
        Ok((dir, core, plan, case))
    }

    /// The journal of `scoped` with U-1 stuck, and the open case of that.
    fn stuck(name: &str) -> R<(TestDir, Core, PlanFile, Case)> {
        let (dir, mut core, plan, _) = scoped(name)?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for to in [InList, Running, Stuck] {
            record_move_in(&mut core, "web", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let case = open_cases(core.events_after(0), "web", &plan).pop();
        Ok((dir, core, plan, case.ok_or("no case")?))
    }

    #[test]
    fn a_case_of_a_live_subcenters_item_is_its_own_unless_it_is_an_owners_answer() -> R {
        let (_dir, core, plan, mut case) = scoped("owner")?;
        assert_eq!(case_owner(&core, "web", &plan, &case).as_deref(), Some("C-1"));
        assert_eq!(case_owner(&core, "other", &plan, &case), None);
        let other = parse_plan(&PLAN.replace("item='P'", "item='Q'")).map_err(|e| format!("{e:?}"))?;
        assert_eq!(case_owner(&core, "web", &other, &case), None);
        case.kind = CaseKind::Answered;
        assert_eq!(case_owner(&core, "web", &plan, &case), None);
        Ok(())
    }

    #[test]
    fn only_an_escalation_of_this_case_gives_it_to_the_center_with_its_text() -> R {
        let (_dir, mut core, plan, case) = scoped("escalated")?;
        for (project, unit, cause, mine) in [
            ("other", "U-1", 7, false),
            ("web", "U-2", 7, false),
            ("web", "U-1", 6, false),
            ("web", "U-1", 7, true),
        ] {
            let data = json!({"text": "too wide for me"});
            let mut event = draft_in(project, ESCALATION, Role::Program, Some(unit), data);
            event.cause = Some(cause);
            core.record(event)?;
            let owner = case_owner(&core, "web", &plan, &case);
            assert_eq!(owner.is_none(), mine, "{project} {unit} {cause}");
            let prompt = case_prompt(core.events_after(0), "web", &plan, &case, &[], "/code");
            assert_eq!(prompt.contains("escalated it:\ntoo wide for me\n"), mine, "{prompt}");
        }
        Ok(())
    }

    #[test]
    fn a_rework_and_a_cut_are_applied_as_the_subcenters() -> R {
        let part = r#"{"title":"t","what":"w","files":["a.rs"],"size":1,"check":"cargo test"}"#;
        let cut = format!("DECISION: cut\n{{\"reason\":\"r\",\"parts\":[{part},{part}]}}");
        for (name, text) in [("rework", "DECISION: rework\n{\"note\":\"again\"}"), ("cut", &cut)] {
            let (_dir, mut core, plan, case) = stuck(name)?;
            handle_subcenter_answer(&mut core, "web", &plan, "C-1", &case, false, text)?;
            let mut events = core.events_after(0).iter().map(Recorded::event);
            let decision = events.find(|e| e.kind == "center_decision").ok_or("no decision")?;
            assert_eq!(decision.who.session.as_deref(), Some("C-1"));
            assert_eq!(decision.data.as_ref().map(|d| &d["outcome"]), Some(&json!(name)));
            assert_eq!(escalation(core.events_after(0), "web", &case), None);
        }
        Ok(())
    }

    #[test]
    fn any_other_a_refused_or_a_failed_answer_goes_to_the_center_with_its_text() -> R {
        let rework = "DECISION: rework\n{\"note\":\"again\"}";
        for (name, kind) in [("question", CaseKind::Question), ("no_rule", CaseKind::NoRule)] {
            let (_dir, mut core, plan, mut case) = stuck(name)?;
            case.kind = kind;
            handle_subcenter_answer(&mut core, "web", &plan, "C-1", &case, false, rework)?;
            assert_eq!(escalation(core.events_after(0), "web", &case), Some(rework), "{name}");
        }
        let rows = [
            ("withdraw", false, "DECISION: withdraw\n{\"reason\":\"not needed\"}"),
            (
                "ask",
                false,
                "DECISION: ask\n{\"question\":\"q\",\"withdraw_item\":true}",
            ),
            ("unread", false, "I do not know"),
            ("refused", false, "DECISION: cut\n{\"reason\":\"r\",\"parts\":[]}"),
            ("failed", true, "DECISION: rework\n{\"note\":\"again\"}"),
        ];
        for (name, is_error, text) in rows {
            let (_dir, mut core, plan, case) = stuck(name)?;
            let signals = handle_subcenter_answer(&mut core, "web", &plan, "C-1", &case, is_error, text)?;
            assert!(signals.is_empty(), "{name}");
            let new = core.events_after(0).last().map(Recorded::event).ok_or("empty")?;
            assert_eq!((new.kind.as_str(), new.cause), (ESCALATION, Some(case.seq)), "{name}");
            assert_eq!(new.unit.as_deref(), Some("U-1"), "{name}");
            assert_eq!(case_owner(&core, "web", &plan, &case), None, "{name}");
            let open = open_cases(core.events_after(0), "web", &plan);
            assert_eq!(open, std::slice::from_ref(&case), "{name}");
            let prompt = case_prompt(core.events_after(0), "web", &plan, &case, &[], "/code");
            assert!(prompt.contains(&format!("escalated it:\n{text}\n")), "{prompt}");
        }
        Ok(())
    }
}
