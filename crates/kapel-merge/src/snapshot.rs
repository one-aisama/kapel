//! Snapshots of merged units and the one-full-run-per-snapshot state machine.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotState {
    Pending,
    Running,
    Green,
    Red,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub number: u32,
    pub head: String,
    pub merged_units: Vec<String>,
    pub state: SnapshotState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunError {
    /// Another full run is in progress.
    Busy,
    /// The snapshot already had its run.
    AlreadyRun,
    /// The snapshot is not running now.
    NotRunning,
    Unknown,
}

#[derive(Debug, Default)]
pub struct Tracker {
    pub snapshots: Vec<Snapshot>,
    /// Merged units (unit, head after merge) not yet in a snapshot.
    pub accumulated: Vec<(String, String)>,
    pub running: Option<u32>,
}

impl Tracker {
    /// Records a merge; returns the number of a snapshot taken at once, if any.
    pub fn record_merge(&mut self, unit: &str, head: &str) -> Option<u32> {
        self.accumulated.push((unit.to_string(), head.to_string()));
        if self.running.is_some() {
            return None;
        }
        self.take_snapshot()
    }

    fn take_snapshot(&mut self) -> Option<u32> {
        let head = self.accumulated.last()?.1.clone();
        let merged_units = self.accumulated.drain(..).map(|(unit, _)| unit).collect();
        let number = self.snapshots.last().map_or(1, |s| s.number + 1);
        self.snapshots.push(Snapshot {
            number,
            head,
            merged_units,
            state: SnapshotState::Pending,
        });
        Some(number)
    }

    fn find(&mut self, number: u32) -> Result<&mut Snapshot, RunError> {
        self.snapshots
            .iter_mut()
            .find(|s| s.number == number)
            .ok_or(RunError::Unknown)
    }

    pub fn start_run(&mut self, number: u32) -> Result<(), RunError> {
        let busy = self.running.is_some();
        let snapshot = self.find(number)?;
        if busy {
            return Err(RunError::Busy);
        }
        if snapshot.state != SnapshotState::Pending {
            return Err(RunError::AlreadyRun);
        }
        snapshot.state = SnapshotState::Running;
        self.running = Some(number);
        Ok(())
    }

    /// Ends the run; returns the number of the one snapshot taken from merges made meanwhile.
    pub fn finish_run(&mut self, number: u32, green: bool) -> Result<Option<u32>, RunError> {
        let snapshot = self.find(number)?;
        match snapshot.state {
            SnapshotState::Running => {}
            SnapshotState::Pending => return Err(RunError::NotRunning),
            _ => return Err(RunError::AlreadyRun),
        }
        snapshot.state = if green {
            SnapshotState::Green
        } else {
            SnapshotState::Red
        };
        self.running = None;
        Ok(self.take_snapshot())
    }

    pub fn last_green(&self) -> Option<&Snapshot> {
        self.snapshots.iter().rev().find(|s| s.state == SnapshotState::Green)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(t: &mut Tracker, units: &[&str]) {
        for u in units {
            t.record_merge(u, &format!("h-{u}"));
        }
    }

    #[test]
    fn merges_during_run_make_one_snapshot() {
        let mut t = Tracker::default();
        assert_eq!(t.record_merge("1", "h1"), Some(1));
        assert_eq!(t.start_run(1), Ok(()));
        merged(&mut t, &["2", "3", "4"]);
        assert_eq!(t.snapshots.len(), 1);
        assert_eq!(t.finish_run(1, true), Ok(Some(2)));
        assert_eq!(t.snapshots.len(), 2);
        assert_eq!(t.snapshots[1].merged_units, ["2", "3", "4"]);
        assert_eq!(t.snapshots[1].head, "h-4");
        assert_eq!(t.snapshots[1].state, SnapshotState::Pending);
        assert!(t.accumulated.is_empty());
    }

    #[test]
    fn busy_and_second_run_are_refused() {
        let mut t = Tracker::default();
        t.record_merge("1", "h1");
        assert_eq!(t.start_run(1), Ok(()));
        assert_eq!(t.start_run(1), Err(RunError::Busy));
        assert_eq!(t.finish_run(1, false), Ok(None));
        assert_eq!(t.start_run(1), Err(RunError::AlreadyRun));
        assert_eq!(t.finish_run(1, true), Err(RunError::AlreadyRun));
    }

    #[test]
    fn marks_and_unknown_number() {
        let mut t = Tracker::default();
        t.record_merge("1", "h1");
        assert_eq!(t.finish_run(1, true), Err(RunError::NotRunning));
        assert_eq!(t.start_run(1), Ok(()));
        assert_eq!(t.finish_run(1, true), Ok(None));
        assert_eq!(t.last_green().map(|s| s.number), Some(1));
        t.record_merge("2", "h2");
        assert_eq!(t.start_run(2), Ok(()));
        assert_eq!(t.finish_run(2, false), Ok(None));
        assert_eq!(t.snapshots[1].state, SnapshotState::Red);
        assert_eq!(t.last_green().map(|s| s.number), Some(1));
        assert_eq!(t.start_run(9), Err(RunError::Unknown));
        assert_eq!(t.finish_run(9, true), Err(RunError::Unknown));
    }
}
