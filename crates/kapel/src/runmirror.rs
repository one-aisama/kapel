//! The run list mirrored from the run events of the journal (R-065, R-064, R-137).

use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_metrics::kind;
use kapel_runs::list::{Run, RunList};
use kapel_runs::run::{ProjectId, Requirements, RunId, RunKind};
use kapel_wire::unpinreplay::replay_unpinned;
use kapel_wire::withdrawnruns::{FinishRunError, finish_listed_run};

/// The run list of one project as the run events of the journal tell it, and the last event seen.
pub struct RunMirror {
    pub list: RunList,
    project: String,
    seen: u64,
}

impl RunMirror {
    /// Replays the run events of `project` in journal order, then the unpins.
    pub fn from_events(events: &[Recorded], project: &str) -> Self {
        let mut mirror = Self {
            list: RunList::default(),
            project: project.to_owned(),
            seen: 0,
        };
        for rec in events {
            let _no_journal_write = mirror.apply(rec, None);
        }
        replay_unpinned(&mut mirror.list, events);
        mirror
    }

    /// Handles the events after the last seen one; a finished run also releases the pins to withdrawn devices.
    /// A run the list does not know is skipped.
    pub fn follow(&mut self, core: &mut Core, pool: &kapel_device::Pool) -> Result<(), CoreError> {
        let fresh = core.events_after(self.seen).to_vec();
        for rec in &fresh {
            self.apply(rec, Some((&mut *core, pool)))?;
        }
        self.seen = core.events_after(0).last().map_or(self.seen, |r| r.event().seq);
        Ok(())
    }

    fn apply(&mut self, rec: &Recorded, release: Option<(&mut Core, &kapel_device::Pool)>) -> Result<(), CoreError> {
        let e = rec.event();
        self.seen = e.seq;
        let device = e.device.as_deref().unwrap_or_default();
        match e.kind.as_str() {
            // The event is Kapel-wide and its device is the lost one; the live sweep may have moved the run already.
            kind::RUN_RETURNED => {
                let run = e.data.as_ref().and_then(|data| data.get("run")?.as_u64());
                if run.is_some_and(|run| self.list.running_on(device).contains(&RunId(run))) {
                    self.list.device_lost(device);
                }
                return Ok(());
            }
            "device_confirmed" => {
                self.list.device_back(device);
                return Ok(());
            }
            _ => {}
        }
        let Some(id) = e.run.as_deref().and_then(|run| run.parse().ok()).map(RunId) else {
            return Ok(());
        };
        if e.project != self.project {
            return Ok(());
        }
        match (e.kind.as_str(), e.outcome, release) {
            (kind::RUN_QUEUED, ..) => self.list.enqueue(Run {
                id,
                project: ProjectId(e.project.clone()),
                kind: RunKind::Short,
                requirements: Requirements::default(),
                enqueued_at: rec.at_ms() / 1000,
            }),
            (kind::RUN_STARTED, ..) => {
                let _unknown_or_started = self.list.start(id, device);
            }
            (kind::RUN_FINISHED, Some(outcome), None) => {
                // A run that is not going is closed while it waits; an unknown one changes nothing.
                if self.list.finish(id, outcome).is_err() {
                    self.list.cancel(id);
                }
            }
            (kind::RUN_FINISHED, Some(outcome), Some((core, pool))) => {
                match finish_listed_run(core, pool, &mut self.list, id, outcome) {
                    Err(FinishRunError::Core(error)) => return Err(error),
                    Err(FinishRunError::List(_)) => {
                        self.list.cancel(id);
                    }
                    Ok(_) => {}
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_device::DeviceId;
    use kapel_model::RunOutcome;
    use kapel_wire::device::device_event;
    use kapel_wire::runevents::{record_run_finished, record_run_queued, record_run_started};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn journal(name: &str) -> Result<Core, Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-runmirror-{}-{name}.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        Ok(Core::open(&path)?)
    }

    #[test]
    fn a_started_run_goes_on_its_device_and_a_finished_one_leaves() -> R {
        let mut core = journal("life")?;
        let mut mirror = RunMirror::from_events(core.events_after(0), "p");
        let pool = kapel_device::Pool::new();
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_queued(&mut core, "other", RunId(2), "U-2")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "a")?;
        mirror.follow(&mut core, &pool)?;
        assert_eq!(
            (mirror.list.running_on("a"), mirror.list.runs().len()),
            (vec![RunId(1)], 0)
        );
        record_run_finished(&mut core, "p", RunId(1), "U-1", Some("a"), RunOutcome::Green)?;
        record_run_finished(&mut core, "p", RunId(5), "U-5", None, RunOutcome::Red)?;
        mirror.follow(&mut core, &pool)?;
        assert!(mirror.list.running_on("a").is_empty() && mirror.list.runs().is_empty());
        Ok(())
    }

    #[test]
    fn a_restart_gives_the_same_list_and_an_unpin_event_is_replayed() -> R {
        let mut core = journal("restart")?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        record_run_started(&mut core, "p", RunId(2), "U-2", "a")?;
        let mut event = crate::recover::program_event("p", "run_unpinned", None);
        event.data = Some(serde_json::json!({"run": 1}));
        core.record(event)?;
        let again = RunMirror::from_events(core.events_after(0), "p");
        assert_eq!(
            (again.list.runs().len(), again.list.running_on("a")),
            (1, vec![RunId(2)])
        );
        assert_eq!(
            again.list.runs(),
            RunMirror::from_events(core.events_after(0), "p").list.runs()
        );
        Ok(())
    }

    #[test]
    fn a_returned_run_waits_after_a_restart_until_it_is_finished_or_the_device_is_confirmed() -> R {
        let mut core = journal("returned")?;
        let pool = kapel_device::Pool::new();
        let a = DeviceId::new("a").map_err(|e| e.to_string())?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "a")?;
        core.record(device_event(kind::RUN_RETURNED, &a, serde_json::json!({"run": 1})))?;
        let mut live = RunMirror::from_events(core.events_after(0), "p");
        assert_eq!((live.list.runs().len(), live.list.running_on("a")), (1, vec![]));
        assert_eq!(live.list.excluded_devices(RunId(1)), ["a".to_owned()]);
        core.record(device_event("device_confirmed", &a, serde_json::json!({})))?;
        live.follow(&mut core, &pool)?;
        assert!(live.list.excluded_devices(RunId(1)).is_empty());
        let again = RunMirror::from_events(core.events_after(0), "p");
        assert!(again.list.excluded_devices(RunId(1)).is_empty());
        record_run_finished(&mut core, "p", RunId(1), "U-1", None, RunOutcome::NoResult)?;
        live.follow(&mut core, &pool)?;
        assert!(live.list.runs().is_empty());
        let again = RunMirror::from_events(core.events_after(0), "p");
        assert!(again.list.runs().is_empty());
        Ok(())
    }
}
