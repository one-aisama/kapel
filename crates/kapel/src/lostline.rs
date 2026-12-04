//! A line lost with its device: its run is closed with no result and its unit orphaned (R-063, R-064, R-115).

use crate::recover::program_event;
use kapel_core::core::{Core, CoreError};
use kapel_device::DeviceId;
use kapel_journal::{Event, Recorded, State};
use kapel_metrics::kind;
use kapel_model::{RunOutcome, UnitStatus};
use kapel_runs::outcome::DEVICE_LOST;
use kapel_runs::run::RunId;
use kapel_wire::active::{ActiveKind, active_now, record_active_ended};
use kapel_wire::device::device_event;
use kapel_wire::linestart::{failures, open_run};
use kapel_wire::runevents::record_run_finished;
use serde_json::{Value, json};

/// What became of a unit whose line was lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LostLine {
    /// The run is closed with no result and the unit is orphaned, to be given out again.
    Retry { unit: String, device: String },
    /// The unit used up its retries; nothing was written.
    GiveUp { unit: String, device: String },
}

/// Records the unit's open run on `device` as returned because the connection broke (R-063, R-064); tells whether it
/// recorded. A run on another device or already returned is left alone.
pub fn broken_connection(core: &mut Core, project: &str, unit: &str, device: &str) -> Result<bool, CoreError> {
    let Some((run, _)) = open_run(core.events_after(0), project, unit).filter(|(_, on)| on == device) else {
        return Ok(false);
    };
    let mut events = core.events_after(0).iter().map(Recorded::event);
    if events
        .any(|e| e.kind == kind::RUN_RETURNED && e.data.as_ref().and_then(|d| d.get("run")?.as_u64()) == Some(run.0))
    {
        return Ok(false);
    }
    let id = DeviceId::new(device).map_err(|e| CoreError::JournalFault(e.to_string()))?;
    let data = json!({"run": run.0, "cause": DEVICE_LOST});
    core.record(device_event(kind::RUN_RETURNED, &id, data))?;
    Ok(true)
}

/// Settles every open run of the project that was returned because its device was lost. A run whose result was
/// handed in is left to its gate.
pub fn settle_lost(core: &mut Core, project: &str, retries: u64) -> Result<Vec<LostLine>, CoreError> {
    let before = core.events_after(0).to_vec();
    let state = State::from_events(&before);
    let events = || before.iter().map(Recorded::event);
    let own = |kind: &'static str| events().filter(move |e| e.kind == kind && e.project == project);
    let returned = || events().filter(|e| e.kind == kind::RUN_RETURNED);
    let number = |e: &Event| e.data.as_ref()?.get("run")?.as_u64();
    let queued = |run: u64| own(kind::RUN_QUEUED).find(|e| e.run == Some(run.to_string()));
    let mut seen = Vec::new();
    let mut lines = Vec::new();
    for lost in returned() {
        let cause = lost.data.as_ref().and_then(|data| data.get("cause"));
        let Some(run) = number(lost) else { continue };
        if cause.and_then(Value::as_str) != Some(DEVICE_LOST) || seen.contains(&run) {
            continue;
        }
        seen.push(run);
        let id = run.to_string();
        let Some(start) = queued(run) else { continue };
        let Some(unit) = start.unit.as_deref() else { continue };
        if own(kind::RUN_FINISHED).any(|e| e.run.as_ref() == Some(&id)) {
            continue;
        }
        let started = own(kind::RUN_STARTED).find(|e| e.run.as_ref() == Some(&id));
        let since = started.unwrap_or(start).seq;
        if own("result_handed_in").any(|e| e.unit.as_deref() == Some(unit) && e.seq > since) {
            continue;
        }
        let times = failures(&before, project, unit);
        let device = lost.device.clone().unwrap_or_default();
        let unit = unit.to_string();
        if times as u64 > retries {
            lines.push(LostLine::GiveUp { unit, device });
        } else if state.status_in(project, &unit) == Some(UnitStatus::Running) {
            core.batch(|core| {
                let outcome = RunOutcome::NoResult;
                record_run_finished(core, project, RunId(run), &unit, lost.device.as_deref(), outcome)?;
                if (active_now(&before).iter()).any(|a| a.kind == ActiveKind::Line && a.id == id) {
                    record_active_ended(core, project, ActiveKind::Line, &id)?;
                }
                let mut orphaned = program_event(project, "unit_orphaned", Some(&unit));
                orphaned.data = Some(json!({"reason": "device lost"}));
                core.record(orphaned).map(drop)
            })?;
            lines.push(LostLine::Retry { unit, device });
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recover::to_give_out;
    use kapel_wire::active::record_active_started;
    use kapel_wire::runevents::{record_run_queued, record_run_started};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A fresh journal where run 1 of running unit U-1 has a line on device `a`.
    fn running(name: &str) -> Result<Core, Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-lostline-{}-{name}.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        let mut core = Core::open(&path)?;
        let mut status = program_event("p", "status", Some("U-1"));
        status.data = Some(json!({"status": "running"}));
        core.record(status)?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "a")?;
        record_active_started(&mut core, "p", ActiveKind::Line, "1", Some("U-1"), "1")?;
        Ok(core)
    }

    /// The journal of `running` where run 1 was returned as lost.
    fn setup(name: &str) -> Result<Core, Box<dyn std::error::Error>> {
        let mut core = running(name)?;
        lose(&mut core)?;
        Ok(core)
    }

    /// Returns run 1 as lost with device `a`.
    fn lose(core: &mut Core) -> R {
        let mut returned = program_event("", kind::RUN_RETURNED, None);
        returned.device = Some("a".into());
        returned.data = Some(json!({"run": 1, "cause": DEVICE_LOST}));
        core.record(returned)?;
        Ok(())
    }

    #[test]
    fn a_lost_line_is_retried_once_with_no_result() -> R {
        let mut core = setup("retry")?;
        let (unit, device) = ("U-1".to_string(), "a".to_string());
        assert_eq!(settle_lost(&mut core, "p", 1)?, [LostLine::Retry { unit, device }]);
        let finished = (core.events_after(0).iter().map(Recorded::event))
            .find(|e| e.kind == kind::RUN_FINISHED)
            .ok_or("not finished")?;
        assert_eq!(
            (finished.outcome, finished.device.as_deref()),
            (Some(RunOutcome::NoResult), Some("a"))
        );
        assert!(active_now(core.events_after(0)).is_empty());
        let text = "wave = 1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        let plan = kapel_plan::parse_plan(text).map_err(|e| format!("{e:?}"))?;
        assert_eq!(to_give_out(core.events_after(0), "p", &plan), ["U-1"]);
        let count = core.events_after(0).len();
        assert!(settle_lost(&mut core, "p", 1)?.is_empty());
        assert_eq!(core.events_after(0).len(), count);
        Ok(())
    }

    #[test]
    fn a_broken_connection_is_returned_once_and_retried() -> R {
        let mut core = running("broken")?;
        let count = core.events_after(0).len();
        assert!(!broken_connection(&mut core, "p", "U-1", "b")?);
        assert_eq!(core.events_after(0).len(), count);
        assert!(broken_connection(&mut core, "p", "U-1", "a")?);
        let events = core.events_after(0);
        assert_eq!(events.len(), count + 1);
        let returned = events.last().ok_or("empty journal")?.event();
        assert_eq!(
            (returned.kind.as_str(), returned.device.as_deref()),
            (kind::RUN_RETURNED, Some("a"))
        );
        assert_eq!(returned.data, Some(json!({"run": 1, "cause": "device_lost"})));
        assert!(!broken_connection(&mut core, "p", "U-1", "a")?);
        assert_eq!(core.events_after(0).len(), count + 1);
        let (unit, device) = ("U-1".to_string(), "a".to_string());
        assert_eq!(settle_lost(&mut core, "p", 1)?, [LostLine::Retry { unit, device }]);
        Ok(())
    }

    #[test]
    fn over_the_limit_gives_up_and_writes_nothing() -> R {
        let mut core = setup("giveup")?;
        let count = core.events_after(0).len();
        let (unit, device) = ("U-1".to_string(), "a".to_string());
        assert_eq!(settle_lost(&mut core, "p", 0)?, [LostLine::GiveUp { unit, device }]);
        assert_eq!(core.events_after(0).len(), count);
        Ok(())
    }

    #[test]
    fn a_failed_local_start_counts_toward_the_retries() -> R {
        let mut core = running("startfailed")?;
        let mut failed = program_event("p", "start_failed", Some("U-1"));
        failed.device = Some("local".into());
        core.record(failed)?;
        lose(&mut core)?;
        let (unit, device) = ("U-1".to_string(), "a".to_string());
        assert_eq!(settle_lost(&mut core, "p", 1)?, [LostLine::GiveUp { unit, device }]);
        Ok(())
    }

    #[test]
    fn without_a_failed_start_one_lost_run_is_retried() -> R {
        let mut core = running("nostartfailed")?;
        lose(&mut core)?;
        let (unit, device) = ("U-1".to_string(), "a".to_string());
        assert_eq!(settle_lost(&mut core, "p", 1)?, [LostLine::Retry { unit, device }]);
        Ok(())
    }

    #[test]
    fn a_handed_in_run_is_left_alone() -> R {
        let mut core = setup("handed")?;
        core.record(program_event("p", "result_handed_in", Some("U-1")))?;
        let count = core.events_after(0).len();
        assert!(settle_lost(&mut core, "p", 1)?.is_empty());
        assert_eq!(core.events_after(0).len(), count);
        Ok(())
    }
}
