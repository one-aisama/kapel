//! Starting and ending a run: green and red leave the list, no result returns it to waiting (R-064).

use kapel_model::RunOutcome;

use crate::list::RunList;
use crate::run::RunId;

/// A run could not be started or finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunError {
    Unknown(RunId),
    AlreadyStarted(RunId),
    /// The device is in the run's excluded list until `device_back`.
    DeviceExcluded(RunId),
}

/// What happened to a run that ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finished {
    Done { counts_as_attempt: bool },
    Requeued,
}

impl RunList {
    /// Records that a waiting run is now on `device`.
    pub fn start(&mut self, id: RunId, device: &str) -> Result<(), RunError> {
        if self.running.contains_key(&id) {
            return Err(RunError::AlreadyStarted(id));
        }
        let at = self.runs.iter().position(|r| r.id == id).ok_or(RunError::Unknown(id))?;
        if self.excluded_devices(id).iter().any(|n| n == device) {
            return Err(RunError::DeviceExcluded(id));
        }
        self.running.insert(id, (self.runs.remove(at), device.to_owned()));
        Ok(())
    }

    /// Ends a started run. No result keeps `enqueued_at`, avoids the device, and is no attempt.
    pub fn finish(&mut self, id: RunId, outcome: RunOutcome) -> Result<Finished, RunError> {
        let (run, device) = self.running.remove(&id).ok_or(RunError::Unknown(id))?;
        if outcome != RunOutcome::NoResult {
            self.excluded.remove(&id);
            return Ok(Finished::Done {
                counts_as_attempt: outcome.counts_as_attempt(),
            });
        }
        self.excluded.entry(id).or_default().push(device);
        self.runs.push(run);
        Ok(Finished::Requeued)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{DeviceView, Placement, place};
    use crate::list::Run;
    use crate::run::{Os, ProjectId, Requirements, RunKind};

    fn list_of(n: u64) -> RunList {
        let mut l = RunList::default();
        for id in 1..=n {
            let (project, kind) = (ProjectId("p".to_owned()), RunKind::Short);
            l.enqueue(Run {
                id: RunId(id),
                project,
                kind,
                requirements: Requirements::default(),
                enqueued_at: id * 10,
            });
        }
        l
    }

    fn dev(name: &str) -> DeviceView {
        DeviceView {
            name: name.into(),
            os: Os::Linux,
            programs: Default::default(),
            total_memory_mb: 8000,
            free_memory_mb: 8000,
            free_cpu_percent: 80,
        }
    }

    #[test]
    fn no_result_returns_the_run_with_its_time_and_the_retry_avoids_the_device() {
        let mut l = list_of(1);
        assert_eq!(l.start(RunId(1), "a"), Ok(()));
        assert_eq!(l.start(RunId(1), "b"), Err(RunError::AlreadyStarted(RunId(1))));
        assert!(l.runs().is_empty());
        assert_eq!(l.finish(RunId(1), RunOutcome::NoResult), Ok(Finished::Requeued));
        assert_eq!(l.runs().iter().map(|r| r.enqueued_at).collect::<Vec<_>>(), [10]);
        let pool = [dev("a"), dev("b")];
        let req = &l.runs()[0].requirements;
        assert_eq!(place(req, &pool, 10, l.excluded_devices(RunId(1))), Placement::On(1));
        assert_eq!(
            place(req, &pool[..1], 10, l.excluded_devices(RunId(1))),
            Placement::WaitBusy
        );
    }

    #[test]
    fn device_back_lets_the_run_use_the_device_and_start_refuses_it_before() {
        let mut l = list_of(1);
        assert_eq!(l.start(RunId(1), "a"), Ok(()));
        assert_eq!(l.finish(RunId(1), RunOutcome::NoResult), Ok(Finished::Requeued));
        assert_eq!(l.start(RunId(1), "a"), Err(RunError::DeviceExcluded(RunId(1))));
        l.device_back("a");
        assert!(l.excluded_devices(RunId(1)).is_empty());
        let req = &l.runs()[0].requirements;
        assert_eq!(
            place(req, &[dev("a")], 10, l.excluded_devices(RunId(1))),
            Placement::On(0)
        );
        assert_eq!(l.start(RunId(1), "a"), Ok(()));
    }

    #[test]
    fn waiting_run_cannot_finish_and_green_or_red_clear_its_excluded_entry() {
        let mut l = list_of(2);
        assert_eq!(l.finish(RunId(1), RunOutcome::Green), Err(RunError::Unknown(RunId(1))));
        for (id, outcome) in [(1, RunOutcome::Green), (2, RunOutcome::Red)] {
            assert_eq!(l.start(RunId(id), "a"), Ok(()));
            assert_eq!(l.finish(RunId(id), RunOutcome::NoResult), Ok(Finished::Requeued));
            assert_eq!(l.excluded_devices(RunId(id)), ["a".to_owned()]);
            assert_eq!(l.start(RunId(id), "b"), Ok(()));
            assert!(l.finish(RunId(id), outcome).is_ok());
            assert!(l.excluded_devices(RunId(id)).is_empty());
        }
    }

    #[test]
    fn green_and_red_leave_and_unknown_runs_are_errors() {
        let mut l = list_of(3);
        for id in [1, 2] {
            assert_eq!(l.start(RunId(id), "a"), Ok(()));
        }
        assert_eq!(
            l.finish(RunId(1), RunOutcome::Green),
            Ok(Finished::Done {
                counts_as_attempt: true
            })
        );
        assert_eq!(
            l.finish(RunId(2), RunOutcome::Red),
            Ok(Finished::Done {
                counts_as_attempt: true
            })
        );
        assert_eq!(l.runs().len(), 1);
        assert_eq!(l.finish(RunId(1), RunOutcome::Red), Err(RunError::Unknown(RunId(1))));
        assert_eq!(l.start(RunId(9), "a"), Err(RunError::Unknown(RunId(9))));
    }
}
