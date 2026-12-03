//! The owner of a case among sub-centers: the live sub-center that answers it, or the center (R-016).

use crate::centercase::{Case, CaseKind};
use crate::subcenterstart::live_scopes;
use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_plan::PlanFile;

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::centerfacts::case_prompt;
    use crate::testdir::TestDir;
    use kapel_model::Role;
    use kapel_plan::parse_plan;
    use serde_json::json;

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
}
