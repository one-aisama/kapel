//! The top line of `kapel status` that shows a journal write failure, and the serving loop's retry of it (R-103).

use kapel_core::core::Core;
use kapel_journal::{Event, KAPEL_WIDE, Who};
use kapel_metrics::threshold::{JOURNAL_WRITE_FAILURE, journal_failure_signal};
use kapel_model::Role;

/// The line for the core's journal fault: `journal write failure: <message>`; none while the journal is healthy.
pub fn fault_line(fault: Option<&str>) -> Option<String> {
    fault.map(|message| format!("journal write failure: {message}"))
}

/// What the health tick remembers between turns.
#[derive(Debug, Default)]
pub struct HealthWatch {
    /// The message of a fault whose signal is not recorded yet.
    pub reported: Option<String>,
}

/// One turn: remembers a journal fault; when no project is `driven` it retries the journal itself, otherwise the
/// gate of the turn retries it and records `merge_refused`. Once writable again, records the failure signal once.
pub fn health_tick(core: &mut Core, watch: &mut HealthWatch, driven: bool) {
    if let (Some(message), None) = (core.journal_fault(), &watch.reported) {
        watch.reported = Some(message.to_string());
    }
    if !driven {
        drop(core.retry_journal());
    }
    if core.journal_fault().is_some() {
        return;
    }
    let Some(message) = watch.reported.take() else {
        return;
    };
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    let event = Event {
        seq: 0,
        kind: JOURNAL_WRITE_FAILURE.to_string(),
        project: KAPEL_WIDE.to_string(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(journal_failure_signal(&message)),
    };
    if core.record(event).is_err() {
        watch.reported = Some(message);
    }
}

#[cfg(test)]
mod tests {
    use super::{HealthWatch, fault_line, health_tick};
    use crate::journalgate::JournalGate;
    use kapel_core::core::Core;

    #[test]
    fn a_healthy_core_records_nothing_and_remembers_nothing() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-health-tick-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let (before, mut watch) = (core.events_after(0).len(), HealthWatch::default());
        health_tick(&mut core, &mut watch, false);
        assert_eq!((core.events_after(0).len(), watch.reported), (before, None));
        Ok(std::fs::remove_dir_all(&dir)?)
    }

    /// The journal text after a fault was set and the tick ran with `driven`, and the core and the watch.
    fn faulted(
        name: &str,
        driven: bool,
    ) -> Result<(Core, HealthWatch, std::path::PathBuf), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-health-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        core.fail_journal_for_tests("disk full");
        let mut watch = HealthWatch::default();
        health_tick(&mut core, &mut watch, driven);
        Ok((core, watch, dir))
    }

    #[test]
    fn without_a_driver_the_tick_retries_and_records_the_signal() -> Result<(), Box<dyn std::error::Error>> {
        let (core, watch, dir) = faulted("free", false)?;
        let text = std::fs::read_to_string(dir.join("j.jsonl"))?;
        assert_eq!((core.journal_fault(), watch.reported), (None, None));
        assert_eq!(text.matches("\"message\":\"disk full\"").count(), 1);
        Ok(std::fs::remove_dir_all(&dir)?)
    }

    #[test]
    fn with_a_driver_the_gate_records_merge_refused_and_the_next_tick_the_signal()
    -> Result<(), Box<dyn std::error::Error>> {
        let (mut core, mut watch, dir) = faulted("driven", true)?;
        assert_eq!(watch.reported.as_deref(), Some("disk full"));
        assert!(core.journal_fault().is_some());
        assert!(JournalGate::default().open(&mut core, "demo"));
        health_tick(&mut core, &mut watch, true);
        health_tick(&mut core, &mut watch, true);
        let text = std::fs::read_to_string(dir.join("j.jsonl"))?;
        assert_eq!(text.matches("merge_refused").count(), 1);
        assert_eq!(text.matches("\"message\":\"disk full\"").count(), 1);
        Ok(std::fs::remove_dir_all(&dir)?)
    }

    #[test]
    fn a_healthy_journal_has_no_line() {
        assert_eq!(fault_line(None), None);
    }

    #[test]
    fn a_fault_becomes_the_failure_line() {
        assert_eq!(
            fault_line(Some("disk full")),
            Some("journal write failure: disk full".to_string())
        );
    }
}
