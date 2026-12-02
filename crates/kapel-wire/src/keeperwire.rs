//! A rule violated twice reaches its counter and is offered to the rules keeper (R-090, R-094).

use crate::base::draft_in;
use kapel_code::ruleskeeper::{CodeRule, ErrorFound, Refusal, RulesKeeper};
use kapel_core::core::{Core, CoreError};
use kapel_env::counter::{Counter, Reached};
use kapel_env::countersignal::{ActionRunner, on_reached};
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use serde_json::json;

/// Offers the rule to a fresh keeper with one finding per violation.
struct Offer {
    rule: CodeRule,
    found: Vec<ErrorFound>,
}

impl ActionRunner for Offer {
    type Error = Vec<Refusal>;

    fn run(&mut self, _reached: &Reached) -> Result<(), Vec<Refusal>> {
        RulesKeeper::default().offer(self.rule.clone(), &self.found)
    }
}

fn of_rule<'a>(
    events: &'a [Recorded],
    project: &'a str,
    kind: &'a str,
    rule: &'a str,
) -> impl Iterator<Item = &'a Event> {
    let rule_of = |e: &Event| e.data.as_ref().and_then(|d| d["rule"].as_str()).map(str::to_string);
    let same = move |e: &&Event| e.kind == kind && e.project == project && rule_of(e).as_deref() == Some(rule);
    events.iter().map(Recorded::event).filter(same)
}

/// Counts the violations of the rule; from the second one offers it to the rules keeper and records the result.
pub fn after_violation(core: &mut Core, project: &str, rule_id: &str, check: Option<&str>) -> Result<(), CoreError> {
    let events = core.events_after(0);
    let found: Vec<ErrorFound> = of_rule(events, project, "rule_violated", rule_id)
        .map(|e| ErrorFound {
            class: rule_id.to_string(),
            finding: e.seq.to_string(),
        })
        .collect();
    if found.len() < 2 || of_rule(events, project, "rules_keeper_accepted", rule_id).any(|_| true) {
        return Ok(());
    }
    let id = format!("violations:{rule_id}");
    let counter = Counter::new(&id, 2, Some("offer to the rules keeper")).ok();
    let reached = counter.and_then(|mut c| found.iter().filter_map(|_| c.record()).last());
    let Some(reached) = reached else { return Ok(()) };
    let signaled = events.iter().map(Recorded::event).any(|e| {
        e.kind == "counter_reached" && e.project == project && e.data.as_ref().is_some_and(|d| d["counter"] == id)
    });
    let last_refusal = of_rule(events, project, "rules_keeper_refused", rule_id)
        .last()
        .and_then(|e| e.data.clone());
    let rule = CodeRule {
        name: rule_id.to_string(),
        class: rule_id.to_string(),
        check: check.map(str::to_string),
    };
    let mut offer = Offer { rule, found };
    let outcome = on_reached(&reached, None, &mut offer);
    let mut drafts = Vec::new();
    if !signaled {
        drafts.push(("counter_reached", outcome.center.data));
    }
    match outcome.action_result {
        Ok(()) => drafts.push(("rules_keeper_accepted", json!({"rule": rule_id, "check": check}))),
        Err(refusals) => {
            let reasons: Vec<String> = refusals.iter().map(ToString::to_string).collect();
            let data = json!({"rule": rule_id, "reasons": reasons});
            if last_refusal.as_ref() != Some(&data) {
                drafts.push(("rules_keeper_refused", data));
            }
        }
    }
    for (kind, data) in drafts {
        core.record(draft_in(project, kind, Role::Center, None, data))?;
    }
    Ok(())
}

/// The rules the keeper accepted for the project with their checks, in journal order.
pub fn accepted_checks(events: &[Recorded], project: &str) -> Vec<(String, String)> {
    let accepted = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "rules_keeper_accepted" && e.project == project);
    accepted
        .filter_map(|e| e.data.as_ref())
        .filter_map(|d| Some((d["rule"].as_str()?.to_string(), d["check"].as_str()?.to_string())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::violation::record_violation;
    use kapel_env::violation::{FoundBy, Violation};

    fn violate(core: &mut Core, project: &str, check: Option<&str>) -> Result<(), Box<dyn std::error::Error>> {
        let violation =
            Violation::new("no-unwrap", "src/a.rs", "executor", FoundBy::Review).map_err(|e| format!("{e:?}"))?;
        record_violation(core, project, &violation)?;
        Ok(after_violation(core, project, "no-unwrap", check)?)
    }

    fn kinds(core: &Core) -> Vec<&str> {
        let all = core.events_after(0).iter().map(|r| r.event().kind.as_str());
        all.filter(|k| *k != "core_started").collect()
    }

    #[test]
    fn one_violation_does_nothing_and_two_with_a_check_are_accepted_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("keeperwire", "accepted")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        violate(&mut core, "demo", Some("clippy"))?;
        assert_eq!(kinds(&core), ["rule_violated"]);
        violate(&mut core, "demo", Some("clippy"))?;
        violate(&mut core, "demo", Some("clippy"))?;
        let expected = [
            "rule_violated",
            "rule_violated",
            "counter_reached",
            "rules_keeper_accepted",
            "rule_violated",
        ];
        assert_eq!(kinds(&core), expected);
        assert_eq!(
            accepted_checks(core.events_after(0), "demo"),
            [("no-unwrap".to_string(), "clippy".to_string())]
        );
        Ok(())
    }

    #[test]
    fn two_without_a_check_are_refused_with_the_reason_and_nothing_goes_to_the_inbox()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("keeperwire", "refused")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for _ in 0..3 {
            violate(&mut core, "demo", None)?;
        }
        let refused: Vec<_> = core
            .events_after(0)
            .iter()
            .map(Recorded::event)
            .filter(|e| e.kind == "rules_keeper_refused")
            .collect();
        assert_eq!(refused.len(), 1);
        assert_eq!(
            refused[0].data,
            Some(json!({"rule": "no-unwrap", "reasons": ["the rule has no mechanical check"]}))
        );
        assert!(kinds(&core).iter().all(|k| !k.contains("inbox")));
        assert!(accepted_checks(core.events_after(0), "demo").is_empty());
        Ok(())
    }

    #[test]
    fn each_project_gets_its_own_counter_reached() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("keeperwire", "projects")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for project in ["a", "b"] {
            violate(&mut core, project, Some("clippy"))?;
            violate(&mut core, project, Some("clippy"))?;
        }
        let reached = core
            .events_after(0)
            .iter()
            .map(Recorded::event)
            .filter(|e| e.kind == "counter_reached");
        assert_eq!(reached.map(|e| e.project.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        Ok(())
    }
}
