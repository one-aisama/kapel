//! The turn's look at the journal: a faulted journal stops the turn until it is written again (R-118).

use kapel_core::core::Core;
use serde_json::json;

/// What was told about the faults, so that one fault is printed once.
#[derive(Default)]
pub struct JournalGate {
    printed: Option<String>,
}

impl JournalGate {
    /// Whether the turn may go on. With the gate closed it retries the journal; while that fails the turn
    /// must do nothing, and after it works the closed time is recorded as `merge_refused`.
    pub fn open(&mut self, core: &mut Core, project: &str) -> bool {
        let Some(fault) = core.journal_fault().map(str::to_owned) else {
            return true;
        };
        if let Err(error) = core.retry_journal() {
            if self.printed.as_ref() != Some(&fault) {
                eprintln!("kapel: the journal cannot be written, the turn waits: {fault} ({error})");
                self.printed = Some(fault);
            }
            return false;
        }
        let data = json!({"reason": "journal write failure", "fault": fault});
        let event =
            json!({"seq": 0, "kind": "merge_refused", "project": project, "who": {"role": "program"}, "data": data});
        if let Ok(event) = serde_json::from_value(event)
            && let Err(error) = core.record(event)
        {
            eprintln!("kapel: an event is not recorded: {error}");
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fault_stops_the_turn_until_the_journal_is_written_again() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-journalgate-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let mut gate = JournalGate::default();
        assert!(gate.open(&mut core, "demo"));
        core.fail_journal_for_tests("disk full");
        std::fs::remove_dir_all(&dir)?;
        assert!(!gate.open(&mut core, "demo") && !gate.open(&mut core, "demo"));
        assert_eq!(gate.printed.as_deref(), Some("disk full"));
        std::fs::create_dir_all(&dir)?;
        assert!(gate.open(&mut core, "demo") && core.journal_fault().is_none());
        let text = std::fs::read_to_string(dir.join("journal.jsonl"))?;
        assert_eq!(text.matches("merge_refused").count(), 1);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
