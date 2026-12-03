//! Records a commit named in an executor's final text that differs from the one the program read (R-058).

use kapel_core::core::{Core, CoreError};
use kapel_gate::readfacts::{AgentReport, ReadFacts};
use kapel_model::RunOutcome;
use kapel_wire::reconcile::gate_facts;

/// Records a `report_mismatch` for every commit named in `text` that is not a prefix of `read`.
/// A failed write is only printed: nothing the executor says changes the hand-in.
pub(crate) fn check(core: &mut Core, project: &str, unit: &str, read: &str, text: &str) {
    for token in named_commits(text) {
        if read.starts_with(&token.to_ascii_lowercase()) {
            continue;
        }
        if let Err(error) = record(core, project, unit, read, token) {
            eprintln!("kapel: an event is not recorded: {error}");
        }
    }
}

fn record(core: &mut Core, project: &str, unit: &str, read: &str, token: &str) -> Result<(), CoreError> {
    // Only the commit is reported, so the size and the outcome are not compared.
    let facts = ReadFacts {
        commit: read.to_owned(),
        size_lines: 0,
        outcome: RunOutcome::Green,
    };
    let report = AgentReport {
        commit: Some(token.to_owned()),
        ..AgentReport::default()
    };
    gate_facts(core, project, unit, facts, &report).map(drop)
}

/// The hex tokens of 7 to 40 characters that follow the word commit, past colons and backticks.
fn named_commits(text: &str) -> impl Iterator<Item = &str> {
    let words = text.split(|c: char| c.is_whitespace() || c == ':' || c == '`');
    let words = words.filter(|word| !word.is_empty());
    words.clone().zip(words.skip(1)).filter_map(|(before, after)| {
        let before = before.trim_start_matches(|c: char| !c.is_alphanumeric());
        let token = after.split(|c: char| !c.is_alphanumeric()).next()?;
        let hex = (7..=40).contains(&token.len()) && token.chars().all(|c| c.is_ascii_hexdigit());
        (hex && before.eq_ignore_ascii_case("commit")).then_some(token)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use serde_json::{Value, json};

    const READ: &str = "0123456789abcdef0123456789abcdef01234567";

    fn mismatches(name: &str, text: &str) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-reportcheck", name)?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        check(&mut core, "acme", "U-1", READ, text);
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let found = events.filter(|event| event.kind == "report_mismatch");
        Ok(found.filter_map(|event| event.data.clone()).collect())
    }

    #[test]
    fn a_lying_text_records_one_mismatch() -> Result<(), Box<dyn std::error::Error>> {
        let found = mismatches("lie", "All green. Commit: `deadbeef1`.")?;
        assert_eq!(
            found,
            [json!({"field": "commit", "read": READ, "reported": "deadbeef1"})]
        );
        Ok(())
    }

    #[test]
    fn a_true_or_silent_text_records_none() -> Result<(), Box<dyn std::error::Error>> {
        let truth = format!("Done in commit 0123456, full commit:{READ}; COMMIT `0123456789AB`.");
        assert!(mismatches("true", &truth)?.is_empty());
        let silent = "I will commit the facade. Commit abc123 is short; recommit deadbeef1; see deadbeef2.";
        assert!(mismatches("silent", silent)?.is_empty());
        Ok(())
    }
}
