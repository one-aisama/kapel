//! Wiring of the wake decision for a waiting session to the journal (R-091).

use crate::base::draft;
use kapel_core::core::{Core, CoreError};
use kapel_metrics::settings::Settings;
use kapel_model::Role;
use kapel_sessions::{WaitDecision, WaitInput, decide_wait};
use serde_json::json;

/// Decides for one session with `wake_margin_secs` from the settings; records `wake_decision` unless it keeps waiting.
#[allow(
    clippy::too_many_arguments,
    reason = "signature fixed by R-091; each input is a distinct fact"
)]
pub fn decide_for_session(
    core: &mut Core,
    settings: &Settings,
    session: &str,
    idle_secs: u64,
    cache_ttl_secs: u64,
    expected_wait_secs: Option<u64>,
    wake_cost: f64,
    fresh_start_cost: f64,
) -> Result<WaitDecision, CoreError> {
    let input = WaitInput {
        idle_secs,
        cache_ttl_secs,
        wake_margin_secs: settings.get("wake_margin_secs").unwrap_or(300),
        expected_wait_secs,
        wake_cost,
        fresh_start_cost,
    };
    let decision = decide_wait(&input);
    let name = match decision {
        WaitDecision::KeepWaiting => return Ok(decision),
        WaitDecision::WakeNow => "wake_now",
        WaitDecision::EndAndStartFresh => "end_and_start_fresh",
    };
    let data = json!({"session": session, "decision": name, "idle_secs": idle_secs});
    core.record(draft("wake_decision", Role::Program, None, data))?;
    Ok(decision)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(name: &str) -> Result<Core, CoreError> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-waker-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        Core::open(&dir.join("journal.jsonl"))
    }

    fn count(core: &Core) -> usize {
        core.events_after(0)
            .iter()
            .filter(|r| r.event().kind == "wake_decision")
            .count()
    }

    #[test]
    fn keep_waiting_records_nothing() -> Result<(), CoreError> {
        let mut core = open("keep")?;
        let d = decide_for_session(&mut core, &Settings::default(), "s1", 0, 3600, Some(10), 1.0, 5.0)?;
        assert_eq!(d, WaitDecision::KeepWaiting);
        assert_eq!(count(&core), 0);
        Ok(())
    }

    #[test]
    fn wake_now_records_one_event() -> Result<(), CoreError> {
        let mut core = open("wake")?;
        let d = decide_for_session(&mut core, &Settings::default(), "s1", 3500, 3600, Some(10), 1.0, 5.0)?;
        assert_eq!(d, WaitDecision::WakeNow);
        assert_eq!(count(&core), 1);
        Ok(())
    }

    #[test]
    fn end_and_start_fresh_records_one_event() -> Result<(), CoreError> {
        let mut core = open("fresh")?;
        let d = decide_for_session(&mut core, &Settings::default(), "s1", 0, 300, Some(3600), 1.0, 2.0)?;
        assert_eq!(d, WaitDecision::EndAndStartFresh);
        assert_eq!(count(&core), 1);
        Ok(())
    }

    #[test]
    fn changed_margin_moves_the_boundary() -> Result<(), CoreError> {
        let mut core = open("margin")?;
        let small = Settings::with_defaults(&[("wake_margin_secs", 30)]);
        let d = decide_for_session(&mut core, &small, "s1", 3500, 3600, Some(10), 1.0, 5.0)?;
        assert_eq!(d, WaitDecision::KeepWaiting);
        let d = decide_for_session(&mut core, &Settings::default(), "s1", 3500, 3600, Some(10), 1.0, 5.0)?;
        assert_eq!(d, WaitDecision::WakeNow);
        Ok(())
    }
}
