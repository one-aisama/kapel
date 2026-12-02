//! The gate keeps the program's facts against the agent's report and records each mismatch (R-058).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_gate::readfacts::{AgentReport, ReadFacts, reconcile};
use kapel_model::Role;
use serde_json::json;

/// Records one `report_mismatch` event per differing field and returns the program's facts.
pub fn gate_facts(
    core: &mut Core,
    project: &str,
    unit: &str,
    read: ReadFacts,
    report: &AgentReport,
) -> Result<ReadFacts, CoreError> {
    let reconciled = reconcile(read, report);
    for m in &reconciled.mismatches {
        let data = json!({"field": m.field, "read": m.read, "reported": m.reported});
        core.record(draft_in(project, "report_mismatch", Role::Program, Some(unit), data))?;
    }
    Ok(reconciled.facts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_model::RunOutcome;

    fn core(name: &str) -> Result<(TestDir, Core), CoreError> {
        let dir = TestDir::new("reconcile", name).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    fn read(outcome: RunOutcome) -> ReadFacts {
        ReadFacts {
            commit: "abc123".to_string(),
            size_lines: 40,
            outcome,
        }
    }

    fn mismatches(core: &Core) -> Vec<&kapel_journal::Event> {
        let all = core.events_after(0).iter().map(|r| r.event());
        all.filter(|e| e.kind == "report_mismatch").collect()
    }

    #[test]
    fn matching_report_records_nothing() -> Result<(), CoreError> {
        let (_dir, mut core) = core("match")?;
        let report = AgentReport {
            commit: Some("abc123".to_string()),
            size_lines: Some(40),
            outcome: Some(RunOutcome::Green),
        };
        let facts = gate_facts(&mut core, "acme", "U-1", read(RunOutcome::Green), &report)?;
        assert_eq!(facts, read(RunOutcome::Green));
        assert!(mismatches(&core).is_empty());
        Ok(())
    }

    #[test]
    fn invented_commit_records_one_mismatch_and_program_commit_wins() -> Result<(), CoreError> {
        let (_dir, mut core) = core("commit")?;
        let report = AgentReport {
            commit: Some("deadbeef".to_string()),
            ..AgentReport::default()
        };
        let facts = gate_facts(&mut core, "acme", "U-1", read(RunOutcome::Green), &report)?;
        assert_eq!(facts.commit, "abc123");
        let found = mismatches(&core);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].project, "acme");
        assert_eq!(found[0].unit.as_deref(), Some("U-1"));
        let data = json!({"field": "commit", "read": "abc123", "reported": "deadbeef"});
        assert_eq!(found[0].data, Some(data));
        Ok(())
    }

    #[test]
    fn green_report_on_red_outcome_records_outcome_mismatch() -> Result<(), CoreError> {
        let (_dir, mut core) = core("outcome")?;
        let report = AgentReport {
            outcome: Some(RunOutcome::Green),
            ..AgentReport::default()
        };
        let facts = gate_facts(&mut core, "acme", "U-1", read(RunOutcome::Red), &report)?;
        assert_eq!(facts.outcome, RunOutcome::Red);
        let found = mismatches(&core);
        assert_eq!(found.len(), 1);
        let field = found[0].data.as_ref().and_then(|d| d.get("field"));
        assert_eq!(field, Some(&json!("outcome")));
        Ok(())
    }
}
