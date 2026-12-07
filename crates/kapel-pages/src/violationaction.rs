//! The owner reports a violation of a text rule (R-087).

use crate::backend::registered;
use crate::live::Live;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_link::Done;
use kapel_wire::centerapply::ApplyError;
use kapel_wire::ownerviolation;
use kapel_wire::planrebuild::from_journal;

/// Records the owner's violation of `rule` at `place`; a refusal records nothing.
pub fn report(
    core: &mut Core,
    live: &mut impl Live,
    project: &str,
    rule: &str,
    place: &str,
    text: &str,
) -> Result<Done, Refusal> {
    if !registered(core.events_after(0), project) {
        return Err(Refusal::Refused(format!("no project {project}")));
    }
    let plan = live
        .plan(project)
        .or_else(|| from_journal(core.events_after(0), project));
    let plan = plan.ok_or_else(|| Refusal::Unavailable("no plan for this project".to_string()))?;
    let rules = live.rules(project);
    ownerviolation::report(core, project, &plan, &rules, rule, place, text).map_err(|e| match e {
        ApplyError::Refused(why) => Refusal::Refused(why),
        ApplyError::Failed(why) => Refusal::Unavailable(why),
    })?;
    let seq = core.events_after(0).last().map(|r| r.event().seq);
    Ok(Done { seq })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use kapel_core::pages::Pages;
    use kapel_env::violation::RULE_VIOLATED;
    use kapel_link::Action;
    use kapel_plan::parse_plan;
    use kapel_wire::planjournal::record_plan_file;
    use serde_json::json;

    struct Rules;

    impl Live for Rules {
        fn rules(&mut self, _project: &str) -> Vec<String> {
            vec!["size".to_string()]
        }
    }

    #[test]
    fn a_violation_action_leaves_the_record_found_by_the_owner() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-violation-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut backend = Backend::new(Rules);
        let action = Action::ReportViolation {
            project: "p".into(),
            rule: "size".into(),
            place: "U-1".into(),
            text: "too long".into(),
        };
        let unregistered = backend.act(&mut core, &action);
        assert!(matches!(unregistered, Err(Refusal::Refused(_))), "{unregistered:?}");
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let registration = json!({"seq": 0, "kind": "project_registered", "project": "p",
            "who": {"role": "program"}, "data": data});
        core.record(serde_json::from_value(registration)?)?;
        let planless = backend.act(&mut core, &action);
        assert!(matches!(planless, Err(Refusal::Unavailable(_))), "{planless:?}");
        record_plan_file(&mut core, "p", &parse_plan("wave=1\n").map_err(|e| format!("{e:?}"))?)?;
        backend.act(&mut core, &action).map_err(|e| format!("{e:?}"))?;
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let found = events.find(|e| e.kind == RULE_VIOLATED).and_then(|e| e.data.clone());
        let want = json!({"rule": "size", "place": "U-1", "who": "too long", "found_by": "owner"});
        assert_eq!(found, Some(want));
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
