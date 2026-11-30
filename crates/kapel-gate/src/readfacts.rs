//! Facts the program reads itself are kept against an agent's report of them (R-058).

use kapel_model::RunOutcome;

/// Facts read by the program from the repository and the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadFacts {
    pub commit: String,
    pub size_lines: u32,
    pub outcome: RunOutcome,
}

/// What the agent claims; a field the agent did not report is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentReport {
    pub commit: Option<String>,
    pub size_lines: Option<u32>,
    pub outcome: Option<RunOutcome>,
}

/// One reported field that differs from the program's reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub field: &'static str,
    pub read: String,
    pub reported: String,
}

/// The facts to use (always the program's) and the differences found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconciled {
    pub facts: ReadFacts,
    pub mismatches: Vec<Mismatch>,
}

/// Compare a report with the facts read; every differing reported field is recorded.
pub fn reconcile(read: ReadFacts, report: &AgentReport) -> Reconciled {
    let mut mismatches = Vec::new();
    let mut check = |field: &'static str, read: String, reported: Option<String>| {
        if let Some(reported) = reported.filter(|r| *r != read) {
            mismatches.push(Mismatch { field, read, reported });
        }
    };
    check("commit", read.commit.clone(), report.commit.clone());
    check(
        "size_lines",
        read.size_lines.to_string(),
        report.size_lines.map(|n| n.to_string()),
    );
    check(
        "outcome",
        read.outcome.label().to_string(),
        report.outcome.map(|o| o.label().to_string()),
    );
    Reconciled {
        facts: read,
        mismatches,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(outcome: RunOutcome) -> ReadFacts {
        ReadFacts {
            commit: "abc123".to_string(),
            size_lines: 40,
            outcome,
        }
    }

    #[test]
    fn invented_commit_is_a_mismatch_and_program_commit_is_used() {
        let report = AgentReport {
            commit: Some("deadbeef".to_string()),
            ..AgentReport::default()
        };
        let r = reconcile(read(RunOutcome::Green), &report);
        assert_eq!(r.facts.commit, "abc123");
        assert_eq!(r.mismatches.len(), 1);
        assert_eq!(r.mismatches[0].field, "commit");
        assert_eq!(r.mismatches[0].reported, "deadbeef");
    }

    #[test]
    fn all_green_against_red_outcome_keeps_facts_red() {
        let report = AgentReport {
            outcome: Some(RunOutcome::Green),
            ..AgentReport::default()
        };
        let r = reconcile(read(RunOutcome::Red), &report);
        assert_eq!(r.facts.outcome, RunOutcome::Red);
        assert_eq!(r.mismatches.len(), 1);
        assert_eq!(r.mismatches[0].field, "outcome");
    }

    #[test]
    fn matching_report_has_no_mismatches() {
        let report = AgentReport {
            commit: Some("abc123".to_string()),
            size_lines: Some(40),
            outcome: Some(RunOutcome::Green),
        };
        let r = reconcile(read(RunOutcome::Green), &report);
        assert!(r.mismatches.is_empty());
        assert!(
            reconcile(read(RunOutcome::Green), &AgentReport::default())
                .mismatches
                .is_empty()
        );
    }
}
