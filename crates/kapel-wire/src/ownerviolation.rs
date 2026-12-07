//! A violation of a text rule that the owner reports is recorded like the center's (R-087).

use crate::centeracts::{already_recorded, system_rules};
use crate::centerapply::ApplyError;
use crate::rulereport::record_one;
use kapel_core::core::Core;
use kapel_env::rulefollowup::Checkability;
use kapel_env::violation::{FoundBy, Violation};
use kapel_plan::PlanFile;

/// Records the owner's violation and its follow-up, once for the same rule and place; `text`, what
/// happened, is the "who" of the record.
pub fn report(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    code_rule_ids: &[String],
    rule: &str,
    place: &str,
    text: &str,
) -> Result<(), ApplyError> {
    let violation = Violation::new(rule, place, text, FoundBy::Owner)
        .map_err(|e| ApplyError::Refused(format!("the violation of `{rule}`: {e}")))?;
    let events = core.events_after(0);
    let mut known = system_rules(events, project)?;
    known.extend_from_slice(code_rule_ids);
    if !known.iter().any(|id| id == rule) {
        let why = format!("unknown rule `{rule}`; the known ids are: {}", known.join(", "));
        return Err(ApplyError::Refused(why));
    }
    if already_recorded(events, project, rule, place, FoundBy::Owner) {
        return Ok(());
    }
    core.batch(|core| {
        record_one(core, project, plan, plan.wave, &violation, &Checkability::Mechanical)
            .map_err(|e| ApplyError::Failed(e.to_string()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centeracts::tests::{R, project};
    use crate::rulereport::rule_items;
    use kapel_env::violation::RULE_VIOLATED;
    use kapel_model::Role;
    use kapel_plan::parse_plan;
    use serde_json::json;

    #[test]
    fn a_system_rule_and_a_code_rule_are_recorded_once_with_their_items() -> R {
        let (_dir, mut core) = project("owner")?;
        let plan = parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let code = ["size".to_string()];
        for rule in ["no-unwrap", "size", "no-unwrap", "size"] {
            report(&mut core, "p", &plan, &code, rule, "U-1", "it was broken").map_err(|e| format!("{e:?}"))?;
        }
        let events = core.events_after(0).iter().map(|r| r.event());
        let found: Vec<_> = events.filter(|e| e.kind == RULE_VIOLATED).collect();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].who.role, Role::Owner);
        let want = json!({"rule": "no-unwrap", "place": "U-1", "who": "it was broken", "found_by": "owner"});
        assert_eq!(found[0].data, Some(want));
        let items = rule_items(core.events_after(0), "p");
        let parents: Vec<_> = items.iter().map(|i| i.parent.clone()).collect();
        assert_eq!(parents, [["no-unwrap"], ["size"]]);
        Ok(())
    }

    #[test]
    fn a_blank_field_and_an_unknown_rule_are_refused_and_record_nothing() -> R {
        let (_dir, mut core) = project("owner-refused")?;
        let plan = parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let code = ["size".to_string()];
        let before = core.events_after(0).len();
        let cases = [
            (" ", "text", "the rule is blank"),
            ("size", " ", "who broke the rule is blank"),
            ("nope", "text", "no-unwrap, size"),
        ];
        for (rule, text, why) in cases {
            let got = report(&mut core, "p", &plan, &code, rule, "U-1", text);
            assert!(
                matches!(&got, Err(ApplyError::Refused(r)) if r.contains(why)),
                "{got:?}"
            );
        }
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }
}
