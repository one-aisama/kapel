//! Estimates the kind of a unit run from the past runs of the project (R-049).

use kapel_journal::Recorded;
use kapel_metrics::kind;
use kapel_runs::run::RunKind;

/// How long the last finished unit run of the project took, by the journal times of its start and finish.
/// Full runs have no unit and are not counted.
fn last_unit_run_ms(events: &[Recorded], project: &str) -> Option<u64> {
    let mut own = events.iter().rev().filter(|r| {
        let e = r.event();
        e.project == project && e.unit.is_some() && e.run.is_some()
    });
    let finished = own.find(|r| r.event().kind == kind::RUN_FINISHED)?;
    let started = own.find(|r| r.event().kind == kind::RUN_STARTED && r.event().run == finished.event().run)?;
    Some(finished.at_ms().saturating_sub(started.at_ms()))
}

/// Short when the last finished unit run of the project took at most `short_run_seconds`, long when longer;
/// short without history.
pub fn unit_run_kind(events: &[Recorded], project: &str, short_run_seconds: u64) -> RunKind {
    match last_unit_run_ms(events, project) {
        Some(took) if took > short_run_seconds.saturating_mul(1000) => RunKind::Long,
        _ => RunKind::Short,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runevents::{record_run_finished, record_run_started};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::RunOutcome;
    use kapel_runs::run::RunId;
    use std::time::Duration;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn run_of(core: &mut Core, project: &str, run: u64, unit: &str, pause_ms: u64) -> R {
        record_run_started(core, project, RunId(run), unit, "a")?;
        std::thread::sleep(Duration::from_millis(pause_ms));
        record_run_finished(core, project, RunId(run), unit, Some("a"), RunOutcome::Green)?;
        Ok(())
    }

    #[test]
    fn a_unit_run_is_short_without_history_and_when_within_the_limit() -> R {
        let dir = TestDir::new("runestimate", "short")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        assert_eq!(unit_run_kind(core.events_after(0), "p", 120), RunKind::Short);
        run_of(&mut core, "p", 1, "U-1", 5)?;
        assert_eq!(unit_run_kind(core.events_after(0), "p", 120), RunKind::Short);
        Ok(())
    }

    #[test]
    fn a_unit_run_is_long_when_the_last_one_took_more_than_the_limit() -> R {
        let dir = TestDir::new("runestimate", "long")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        run_of(&mut core, "p", 1, "U-1", 20)?;
        assert_eq!(unit_run_kind(core.events_after(0), "p", 0), RunKind::Long);
        assert_eq!(unit_run_kind(core.events_after(0), "q", 0), RunKind::Short);
        Ok(())
    }

    #[test]
    fn only_the_last_unit_run_counts() -> R {
        let dir = TestDir::new("runestimate", "last")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        run_of(&mut core, "p", 1, "U-1", 20)?;
        run_of(&mut core, "p", 2, "U-2", 0)?;
        let last = last_unit_run_ms(core.events_after(0), "p").ok_or("no run")?;
        assert_eq!(
            unit_run_kind(core.events_after(0), "p", 0),
            if last > 0 { RunKind::Long } else { RunKind::Short }
        );
        assert!(last < 20);
        Ok(())
    }
}
