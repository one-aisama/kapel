//! Estimates the kind of a unit run from the past runs of the project (R-049).

use kapel_journal::Recorded;
use kapel_metrics::kind;
use kapel_runs::run::RunKind;

/// How long the last finished unit run of the project took, by the journal times of its start and finish.
/// Full runs have no unit and are not counted.
fn last_unit_run_ms(events: &[Recorded], project: &str) -> Option<u64> {
    let own = |r: &&Recorded| {
        let e = r.event();
        e.project == project && e.unit.is_some() && e.run.is_some()
    };
    events
        .iter()
        .rev()
        .filter(own)
        .filter(|r| r.event().kind == kind::RUN_FINISHED)
        .find_map(|finished| {
            let started = events
                .iter()
                .rev()
                .filter(own)
                .find(|r| r.event().kind == kind::RUN_STARTED && r.event().run == finished.event().run)?;
            Some(finished.at_ms().saturating_sub(started.at_ms()))
        })
}

/// Short when the last finished unit run of the project took at most `short_run_seconds`, long when longer or
/// without history.
pub fn unit_run_kind(events: &[Recorded], project: &str, short_run_seconds: u64) -> RunKind {
    match last_unit_run_ms(events, project) {
        Some(took) if took <= short_run_seconds.saturating_mul(1000) => RunKind::Short,
        _ => RunKind::Long,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runevents::{
        last_full_run_ms, record_full_run_finished, record_full_run_started, record_run_finished, record_run_started,
    };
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
    fn a_unit_run_is_long_without_history_and_short_when_within_the_limit() -> R {
        let dir = TestDir::new("runestimate", "short")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        assert_eq!(unit_run_kind(core.events_after(0), "p", 120), RunKind::Long);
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
        assert_eq!(unit_run_kind(core.events_after(0), "q", 120), RunKind::Long);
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

    #[test]
    fn a_finish_without_a_start_is_skipped() -> R {
        let dir = TestDir::new("runestimate", "nostart")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        run_of(&mut core, "p", 1, "U-1", 0)?;
        record_run_finished(&mut core, "p", RunId(2), "U-2", None, RunOutcome::NoResult)?;
        assert_eq!(unit_run_kind(core.events_after(0), "p", 120), RunKind::Short);
        Ok(())
    }

    #[test]
    fn a_later_full_run_does_not_count() -> R {
        let dir = TestDir::new("runestimate", "full")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        run_of(&mut core, "p", 1, "U-1", 0)?;
        record_full_run_started(&mut core, "p", RunId(2), 1, RunKind::Short)?;
        std::thread::sleep(Duration::from_millis(40));
        record_full_run_finished(&mut core, "p", RunId(2), RunOutcome::Green)?;
        let unit = last_unit_run_ms(core.events_after(0), "p").ok_or("no unit run")?;
        let full = last_full_run_ms(core.events_after(0), "p").ok_or("no full run")?;
        assert!(unit < full);
        assert_eq!(unit_run_kind(core.events_after(0), "p", 120), RunKind::Short);
        Ok(())
    }
}
