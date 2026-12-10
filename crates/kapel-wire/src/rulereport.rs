//! A reviewer's violation lines become violation records and conversion items (R-087).

use crate::base::draft_in;
use crate::planjournal::record_item_added;
use crate::planrebuild::Events;
use crate::violation::record_violation;
use kapel_core::core::{Core, CoreError};
use kapel_env::rulefollowup::{Checkability, FollowUp, FollowUpError, follow_up};
use kapel_env::violation::{FoundBy, Violation, ViolationError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::{Item, PlanFile};
use serde_json::{Value, json};

/// Why a report cannot be applied.
#[derive(Debug, thiserror::Error)]
pub enum RuleReportError {
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error("bad violation: {0:?}")]
    Violation(ViolationError),
    #[error("no follow-up: {0:?}")]
    FollowUp(FollowUpError),
}

/// The pairs (rule id, place) of the lines `VIOLATED: <rule id> | <place>`, each pair once.
pub fn parse(reasons: &str) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for line in reasons.lines() {
        let Some((rule, place)) = line.strip_prefix("VIOLATED:").and_then(|rest| rest.split_once('|')) else {
            continue;
        };
        let pair = (rule.trim().to_string(), place.trim().to_string());
        if !pair.0.is_empty() && !pair.1.is_empty() && !pairs.contains(&pair) {
            pairs.push(pair);
        }
    }
    pairs
}

fn text<'a>(data: &'a Value, name: &str) -> Option<&'a str> {
    data.get(name)?.as_str()
}

/// The conversion items recorded by rule_item_added events of the project.
pub fn rule_items<'a>(events: impl Events<'a>, project: &str) -> Vec<Item> {
    let ours = events.into_iter().map(Recorded::event);
    let added = ours.filter(|e| e.project == project && e.kind == "rule_item_added");
    added
        .filter_map(|e| {
            let data = e.data.as_ref()?;
            let parent = data.get("parent")?.as_array()?;
            Some(Item {
                id: text(data, "item")?.to_string(),
                title: text(data, "title")?.to_string(),
                parent: parent.iter().filter_map(|p| p.as_str().map(str::to_string)).collect(),
                wave: u32::try_from(data.get("wave")?.as_u64()?).ok()?,
                unclear: false,
                view: false,
            })
        })
        .collect()
}

/// Records the violations of the known rules and one conversion item per rule; unknown rules are noted.
pub fn apply(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    wave: u32,
    known_ids: &[String],
    reasons: &str,
    who: &str,
) -> Result<(), RuleReportError> {
    for (rule, place) in parse(reasons) {
        if !known_ids.contains(&rule) {
            let data = json!({"rule": rule, "place": place});
            core.record(draft_in(project, "rule_report_unknown", Role::Program, None, data))?;
            continue;
        }
        let violation = Violation::new(&rule, &place, who, FoundBy::Review).map_err(RuleReportError::Violation)?;
        record_one(core, project, plan, wave, &violation, &Checkability::Mechanical)?;
    }
    Ok(())
}

/// Records one violation and what follows it: the rule's conversion item, once, or its clarification.
pub(crate) fn record_one(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    wave: u32,
    violation: &Violation,
    how: &Checkability,
) -> Result<(), RuleReportError> {
    record_violation(core, project, violation)?;
    let mut items: Vec<(Item, bool)> = plan.items.iter().map(|i| (i.clone(), true)).collect();
    items.extend(rule_items(core.events_after(0), project).into_iter().map(|i| (i, true)));
    let new_id = (1..)
        .map(|n| format!("RULE-{n}"))
        .find(|id| items.iter().all(|(i, _)| i.id != *id))
        .unwrap_or_default();
    match follow_up(violation, how, &items, &new_id, wave).map_err(RuleReportError::FollowUp)? {
        FollowUp::AddItem(item) => {
            let data = json!({"item": item.id, "title": item.title, "parent": item.parent, "wave": item.wave});
            core.record(draft_in(project, "rule_item_added", Role::Program, None, data))?;
            record_item_added(core, project, plan, &item)?;
        }
        FollowUp::ClarifyRule(event) => {
            core.record(draft_in(project, &event.kind, Role::Center, None, event.data))?;
        }
        FollowUp::AlreadyPlanned { item } => {
            let data = json!({"item": item, "rule": violation.rule(), "place": violation.place()});
            core.record(draft_in(project, "rule_item_violated", Role::Program, None, data))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_plan::parse_plan;

    fn kinds(core: &Core) -> Vec<String> {
        core.events_after(0)
            .iter()
            .map(|r| r.event().kind.clone())
            .filter(|k| k != "core_started")
            .collect()
    }

    fn run(name: &str, reports: &[&str]) -> Result<(Vec<String>, Vec<Item>), Box<dyn std::error::Error>> {
        let dir = TestDir::new("rulereport", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let known = vec!["no-unwrap".to_string()];
        for reasons in reports {
            apply(&mut core, "demo", &plan, 1, &known, reasons, "reviewer-1")?;
        }
        Ok((kinds(&core), rule_items(core.events_after(0), "demo")))
    }

    #[test]
    fn parse_keeps_exact_lines_once() {
        let text = "VIOLATED: a | x.rs\nnote\nVIOLATED:  | y\nVIOLATED: b |\nVIOLATED: a | x.rs";
        assert_eq!(parse(text), [("a".to_string(), "x.rs".to_string())]);
    }

    #[test]
    fn one_violation_gives_a_record_and_one_item_with_the_rule_as_parent() -> Result<(), Box<dyn std::error::Error>> {
        let (kinds, items) = run("one", &["VIOLATED: no-unwrap | src/a.rs"])?;
        assert_eq!(kinds, ["rule_violated", "rule_item_added", "plan_change"]);
        assert_eq!(
            (items[0].id.as_str(), items[0].parent.clone()),
            ("RULE-1", vec!["no-unwrap".to_string()])
        );
        let dir = TestDir::new("rulereport", "record")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let known = vec!["no-unwrap".to_string()];
        apply(
            &mut core,
            "demo",
            &plan,
            1,
            &known,
            "VIOLATED: no-unwrap | src/a.rs",
            "reviewer-1",
        )?;
        let found = core
            .events_after(0)
            .iter()
            .map(|r| r.event())
            .find(|e| e.kind == "rule_violated");
        let event = found.ok_or("no rule_violated event")?;
        assert_eq!(event.who.role, Role::Reviewer);
        let want = json!({"rule": "no-unwrap", "place": "src/a.rs", "who": "reviewer-1", "found_by": "review"});
        assert_eq!(event.data, Some(want));
        Ok(())
    }

    #[test]
    fn a_second_violation_of_the_same_rule_adds_no_second_item() -> Result<(), Box<dyn std::error::Error>> {
        let (kinds, items) = run("twice", &["VIOLATED: no-unwrap | a.rs", "VIOLATED: no-unwrap | b.rs"])?;
        assert_eq!(
            kinds,
            [
                "rule_violated",
                "rule_item_added",
                "plan_change",
                "rule_violated",
                "rule_item_violated"
            ]
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "RULE-1");
        Ok(())
    }

    #[test]
    fn the_second_violation_is_attached_to_the_existing_item() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("rulereport", "attached")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let how = Checkability::Mechanical;
        for (rule, place) in [("r-a", "a.rs"), ("r-a", "b.rs"), ("r-b", "c.rs")] {
            let violation = Violation::new(rule, place, "reviewer-1", FoundBy::Review).map_err(|e| format!("{e:?}"))?;
            record_one(&mut core, "demo", &plan, 1, &violation, &how)?;
        }
        let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
        let count = |kind: &str| events.iter().filter(|e| e.kind == kind).count();
        assert_eq!((count("rule_violated"), count("rule_item_violated")), (3, 1));
        let attached = events
            .iter()
            .find(|e| e.kind == "rule_item_violated")
            .ok_or("no event")?;
        let want = json!({"item": "RULE-1", "rule": "r-a", "place": "b.rs"});
        assert_eq!(attached.data, Some(want));
        let ids: Vec<String> = rule_items(core.events_after(0), "demo")
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(ids, ["RULE-1", "RULE-2"]);
        Ok(())
    }

    #[test]
    fn an_unknown_id_gives_only_the_unknown_record() -> Result<(), Box<dyn std::error::Error>> {
        let (kinds, items) = run("unknown", &["VIOLATED: nope | a.rs"])?;
        assert_eq!(kinds, ["rule_report_unknown"]);
        assert!(items.is_empty());
        Ok(())
    }

    #[test]
    fn a_rule_that_cannot_be_checked_is_clarified_and_gets_no_item() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("rulereport", "clarified")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?;
        let violation =
            Violation::new("no-unwrap", "a.rs", "reviewer-1", FoundBy::Review).map_err(|e| format!("{e:?}"))?;
        let how = Checkability::NotMechanical {
            clarified_text: "new text".into(),
            reason: "needs judgement".into(),
        };
        record_one(&mut core, "demo", &plan, 1, &violation, &how)?;
        assert_eq!(kinds(&core), ["rule_violated", "rule_clarified"]);
        assert!(rule_items(core.events_after(0), "demo").is_empty());
        let last = core.events_after(0).last().ok_or("no event")?.event();
        assert_eq!(last.who.role, Role::Center);
        let want = json!({"rule": "no-unwrap", "clarified_text": "new text", "reason": "needs judgement"});
        assert_eq!(last.data, Some(want));
        Ok(())
    }
}
