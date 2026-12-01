//! Releasing waiting runs from a withdrawn device (R-137, R-065).

use crate::list::RunList;
use crate::run::RunId;

impl RunList {
    /// Ids of the waiting runs pinned to `device`, in list order; changes nothing.
    pub fn pinned_to(&self, device: &str) -> Vec<RunId> {
        self.runs
            .iter()
            .filter(|r| r.requirements.device.as_deref() == Some(device))
            .map(|r| r.id)
            .collect()
    }

    /// Drops the pin of every waiting run pinned to `device` and returns their ids.
    /// Started runs are not touched: they finish on the device.
    pub fn release_device(&mut self, device: &str) -> Vec<RunId> {
        let hit = self.pinned_to(device);
        for run in self.runs.iter_mut().filter(|r| hit.contains(&r.id)) {
            run.requirements.device = None;
        }
        hit
    }

    /// Drops the pin of one waiting run; true when a pin was dropped.
    /// An unknown, started or unpinned run changes nothing.
    pub fn release_run(&mut self, id: RunId) -> bool {
        self.runs
            .iter_mut()
            .find(|r| r.id == id)
            .is_some_and(|r| r.requirements.device.take().is_some())
    }
}

#[cfg(test)]
mod tests {
    use kapel_model::RunOutcome;

    use super::*;
    use crate::device::{DeviceView, Placement, place};
    use crate::list::Run;
    use crate::outcome::Finished;
    use crate::run::{Os, ProjectId, Requirements, RunKind};

    fn run(id: u64, pin: Option<&str>) -> Run {
        Run {
            id: RunId(id),
            project: ProjectId("p".to_owned()),
            kind: RunKind::Short,
            requirements: Requirements {
                os: Some(Os::Linux),
                min_memory_mb: 100,
                device: pin.map(str::to_owned),
                ..Requirements::default()
            },
            enqueued_at: id * 10,
        }
    }

    #[test]
    fn withdrawing_a_device_frees_the_queue_and_leaves_the_going_run() {
        let mut list = RunList::default();
        for (id, pin) in [(1, None), (2, Some("a")), (3, Some("b")), (4, None)] {
            list.enqueue(run(id, pin));
        }
        assert_eq!(list.start(RunId(4), "a"), Ok(()));
        let before = list.runs().to_vec();
        assert_eq!(list.pinned_to("a"), [RunId(2)]);
        assert_eq!(list.runs(), before);
        assert_eq!(list.release_device("a"), [RunId(2)]);
        assert_eq!(list.runs(), [run(1, None), run(2, None), run(3, Some("b"))]);
        assert_eq!(list.running_on("a"), [RunId(4)]);
        assert_eq!(
            list.finish(RunId(4), RunOutcome::Green),
            Ok(Finished::Done {
                counts_as_attempt: true
            })
        );
        let only_b = [DeviceView {
            name: "b".to_owned(),
            os: Os::Linux,
            programs: Default::default(),
            total_memory_mb: 8000,
            free_memory_mb: 8000,
            free_cpu_percent: 80,
        }];
        for waiting in list.runs() {
            let need = waiting.requirements.clone();
            assert_eq!(place(&need, &only_b, 10, &[]), Placement::On(0));
            assert_eq!(place(&need, &[], 10, &[]), Placement::NoSuitableDevice { need });
        }
    }

    #[test]
    fn a_started_pinned_run_is_released_only_after_it_waits_again() {
        let mut list = RunList::default();
        list.enqueue(run(1, Some("a")));
        assert_eq!(list.start(RunId(1), "a"), Ok(()));
        assert!(list.pinned_to("a").is_empty());
        assert!(list.release_device("a").is_empty());
        assert_eq!(list.running_on("a"), [RunId(1)]);
        assert_eq!(list.finish(RunId(1), RunOutcome::NoResult), Ok(Finished::Requeued));
        assert_eq!(list.runs(), [run(1, Some("a"))]);
        assert_eq!(list.release_device("a"), [RunId(1)]);
        assert_eq!(list.runs(), [run(1, None)]);
    }

    #[test]
    fn release_run_drops_only_the_pin_of_that_waiting_run() {
        let mut list = RunList::default();
        for (id, pin) in [(1, Some("a")), (2, Some("a")), (3, None), (4, Some("a"))] {
            list.enqueue(run(id, pin));
        }
        assert_eq!(list.start(RunId(4), "a"), Ok(()));
        let before = list.runs().to_vec();
        for id in [9, 3, 4] {
            assert!(!list.release_run(RunId(id)), "{id}");
            assert_eq!(list.runs(), before);
        }
        assert_eq!(list.running[&RunId(4)].0, run(4, Some("a")));
        assert!(list.release_run(RunId(2)));
        assert_eq!(list.runs(), [run(1, Some("a")), run(2, None), run(3, None)]);
        assert!(!list.release_run(RunId(2)));
    }
}
