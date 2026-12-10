//! Plan intake: an item without a known parent is rejected with a record (R-032).

use crate::base::draft_in;
use crate::planrebuild::Events;
use crate::rulereport::rule_items;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::{PlanFile, PlanIssue, validate_plan};
use serde_json::json;

const REJECTED: &str = "plan_item_rejected";

/// A rejected item with one of its reasons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reject {
    pub item: String,
    pub reason: String,
}

/// The external parents that exist: the requirements, the project's published versions and owner's remarks.
pub fn known_parents<'a>(events: impl Events<'a>, project: &str, requirements: &[String]) -> Vec<String> {
    let mut known = requirements.to_vec();
    known.extend(
        [
            "kapel:R-090",
            "kapel:R-096",
            "kapel:R-112",
            "kapel:R-114",
            "kapel:R-150",
        ]
        .map(String::from),
    );
    for e in events
        .clone()
        .into_iter()
        .map(Recorded::event)
        .filter(|e| e.project == project)
    {
        let (prefix, field) = match e.kind.as_str() {
            "version_published" => ("version", "version"),
            "owner_remark" => ("remark", "id"),
            "view_impact" => ("view", "id"),
            _ => continue,
        };
        if let Some(id) = e.data.as_ref().and_then(|d| d.get(field)?.as_str()) {
            known.push(format!("{prefix}:{id}"));
        }
    }
    known.extend(rule_items(events, project).into_iter().flat_map(|i| i.parent));
    known
}

/// The items none of whose parents is known, and then those left without a parent by their rejection.
pub fn rejected(plan: &PlanFile, known: &[String]) -> Vec<Reject> {
    let mut rest = plan.clone();
    let mut out = Vec::new();
    loop {
        let issues = validate_plan(&rest, known);
        let unknown = |item: &str, parent: &str| {
            issues
                .iter()
                .any(|i| matches!(i, PlanIssue::UnknownParent { item: a, parent: b } if a == item && b == parent && !known.contains(b)))
        };
        let gone: Vec<String> = rest
            .items
            .iter()
            .filter(|i| i.parent.iter().all(|p| unknown(&i.id, p)))
            .map(|i| i.id.clone())
            .collect();
        if gone.is_empty() {
            return out;
        }
        for issue in &issues {
            if let PlanIssue::ItemWithoutParent(item) | PlanIssue::UnknownParent { item, .. } = issue
                && gone.contains(item)
            {
                out.push(Reject {
                    item: item.clone(),
                    reason: issue.to_string(),
                });
            }
        }
        rest.items.retain(|i| !gone.contains(&i.id));
    }
}

/// Writes one rejection event per item and reason that the journal does not hold yet; returns their number.
pub fn record(core: &mut Core, project: &str, rejects: &[Reject]) -> Result<usize, CoreError> {
    core.batch(|core| {
        let mut count = 0;
        for r in rejects {
            let data = json!({"item": r.item, "reason": r.reason});
            let mut events = core.events_after(0).iter().map(Recorded::event);
            if events.any(|e| e.kind == REJECTED && e.project == project && e.data.as_ref() == Some(&data)) {
                continue;
            }
            core.record(draft_in(project, REJECTED, Role::Program, None, data))?;
            count += 1;
        }
        Ok(count)
    })
}

/// The plan without the rejected items and their units.
pub fn accepted(plan: &PlanFile, rejects: &[Reject]) -> PlanFile {
    let kept = |id: &str| !rejects.iter().any(|r| r.item == id);
    let mut out = plan.clone();
    out.items.retain(|i| kept(&i.id));
    out.units.retain(|u| kept(&u.item));
    out
}

/// The known parents plus the items whose parent chain reaches one of them, for the give-out link check.
pub fn linked(plan: &PlanFile, known: &[String]) -> Vec<String> {
    let mut out = known.to_vec();
    loop {
        let before = out.len();
        for i in &plan.items {
            if !out.contains(&i.id) && i.parent.iter().any(|p| out.contains(p)) {
                out.push(i.id.clone());
            }
        }
        if out.len() == before {
            return out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_plan::parse_plan;

    const PLAN: &str = r#"
wave = 1
item = [
  { id = "P-4", title = "Child", parent = ["P-1"], wave = 1 },
  { id = "P-1", title = "With", parent = ["R-1", "R-9"], wave = 1 },
  { id = "P-2", title = "Without", wave = 1 },
  { id = "P-3", title = "Unknown", parent = ["remark:8"], wave = 1 },
  { id = "P-5", title = "Orphan", parent = ["P-3"], wave = 1 },
]
unit = [
  { id = "U-1", item = "P-1", title = "One", files = ["a.rs"], size = 10, what = "x" },
  { id = "U-2", item = "P-5", title = "Two", files = ["b.rs"], size = 10, what = "y" },
]
"#;

    #[test]
    fn items_without_a_known_parent_are_rejected_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("planintake", "once")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let rejects = rejected(&plan, &["R-1".to_string()]);
        let reasons: Vec<&str> = rejects.iter().map(|r| r.reason.as_str()).collect();
        let want = [
            "P-2: item has no parent",
            "P-3: parent remark:8 is unknown",
            "P-5: parent P-3 is unknown",
        ];
        assert_eq!(reasons, want);
        assert_eq!(record(&mut core, "p", &rejects)?, 3);
        assert_eq!(record(&mut core, "p", &rejects)?, 0);
        let data = core.events_after(0).last().and_then(|r| r.event().data.clone());
        assert_eq!(data, Some(json!({"item": "P-5", "reason": want[2]})));
        assert_eq!(core.events_after(1).len(), 3);
        let left = accepted(&plan, &rejects);
        let items: Vec<&str> = left.items.iter().map(|i| i.id.as_str()).collect();
        let units: Vec<&str> = left.units.iter().map(|u| u.id.as_str()).collect();
        assert_eq!((items, units), (vec!["P-4", "P-1"], vec!["U-1"]));
        Ok(())
    }

    #[test]
    fn environment_parents_are_known_only_from_the_fixed_list() -> Result<(), Box<dyn std::error::Error>> {
        let plan = parse_plan(
            r#"
wave = 1
item = [
  { id = "P-1", title = "Env", parent = ["kapel:R-112"], wave = 1 },
  { id = "P-2", title = "Other", parent = ["kapel:R-999"], wave = 1 },
  { id = "P-3", title = "Plain", parent = ["R-112"], wave = 1 },
]
"#,
        )
        .map_err(|e| format!("{e:?}"))?;
        let requirements = ["R-001", "R-002", "R-003"].map(String::from);
        let known = known_parents(&[], "p", &requirements);
        let gone: Vec<String> = rejected(&plan, &known).into_iter().map(|r| r.item).collect();
        assert_eq!(gone, ["P-2", "P-3"]);
        Ok(())
    }

    #[test]
    fn a_child_of_an_accepted_item_is_linked() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("planintake", "linked")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let data = json!({"version": "0.1.0"});
        core.record(draft_in("p", "version_published", Role::Program, None, data))?;
        let known = known_parents(core.events_after(0), "p", &["R-1".to_string()]);
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        let want = [
            "R-1",
            "kapel:R-090",
            "kapel:R-096",
            "kapel:R-112",
            "kapel:R-114",
            "kapel:R-150",
            "version:0.1.0",
            "P-1",
            "P-4",
        ];
        assert_eq!(linked(&plan, &known), want);
        Ok(())
    }

    #[test]
    fn a_rule_item_parent_is_known_and_other_unknown_ones_are_not() -> Result<(), Box<dyn std::error::Error>> {
        use crate::planview::view;
        use crate::rulereport::record_one;
        use kapel_env::rulefollowup::Checkability;
        use kapel_env::violation::{FoundBy, Violation};
        let dir = TestDir::new("planintake", "rule-parent")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(
            r#"
wave = 1
item = [
  { id = "P-1", title = "Stray", parent = ["no-such-rule"], wave = 1 },
]
"#,
        )
        .map_err(|e| format!("{e:?}"))?;
        let violation = Violation::new("no-unwrap", "a.rs", "rev", FoundBy::Review).map_err(|e| format!("{e:?}"))?;
        record_one(&mut core, "p", &plan, 1, &violation, &Checkability::Mechanical)?;
        let seen = view(&plan, core.events_after(0), "p", &[]);
        let ids: Vec<&str> = seen.plan.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["RULE-1"]);
        let gone: Vec<&str> = seen.rejects.iter().map(|r| r.item.as_str()).collect();
        assert_eq!(gone, ["P-1"]);
        Ok(())
    }
}
