//! Violations of text rules recorded in the journal (R-087).

use crate::base::draft;
use kapel_core::core::{Core, CoreError};
use kapel_env::violation::{FoundBy, Violation};
use kapel_model::Role;

/// Appends the rule_violated event of a violation to the journal under the project.
pub fn record_violation(core: &mut Core, project: &str, violation: &Violation) -> Result<(), CoreError> {
    let role = match violation.found_by() {
        FoundBy::Review => Role::Reviewer,
        FoundBy::CenterAnalysis => Role::Center,
        FoundBy::Owner => Role::Owner,
    };
    // The empty device and absent package version of the EnvEvent stay unset in the draft.
    let found = violation.event();
    let mut event = draft(&found.kind, role, None, found.data);
    event.project = project.to_string();
    core.record(event).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use serde_json::json;

    #[test]
    fn violation_survives_reopen_and_is_counted() -> Result<(), Box<dyn std::error::Error>> {
        let finders = [
            (FoundBy::Review, Role::Reviewer, "review"),
            (FoundBy::CenterAnalysis, Role::Center, "center_analysis"),
            (FoundBy::Owner, Role::Owner, "owner"),
        ];
        for (found_by, role, name) in finders {
            let dir = TestDir::new("violation", name)?;
            let path = dir.join("j.jsonl");
            let violation = Violation::new("no-unwrap", "src/a.rs", "executor", found_by);
            let violation = violation.map_err(|e| format!("{e:?}"))?;
            record_violation(&mut Core::open(&path)?, "demo", &violation)?;

            let core = Core::open(&path)?;
            let events = core.events_after(0);
            let all = events.iter().map(|r| r.event());
            let recorded: Vec<_> = all.filter(|e| e.kind == "rule_violated").collect();
            assert_eq!(recorded.len(), 1);
            let event = recorded[0];
            assert_eq!(event.project, "demo");
            assert_eq!(event.who.role, role);
            assert_eq!((&event.device, &event.package_version), (&None, &None));
            let data = json!({"rule": "no-unwrap", "place": "src/a.rs", "who": "executor", "found_by": name});
            assert_eq!(event.data, Some(data));
            assert_eq!(kapel_metrics::rules::violated_rules(events), ["no-unwrap"]);
        }
        Ok(())
    }
}
