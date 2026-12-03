//! The attempt number of a unit event: how many times the unit's run was queued so far (R-100).

use crate::event::Event;
use crate::read::parse_line;
use std::collections::HashMap;

const RUN_QUEUED: &str = "run_queued";

/// Counts of `run_queued` events by (project, unit).
#[derive(Debug, Default)]
pub(crate) struct Attempts {
    counts: HashMap<(String, String), u32>,
    /// Keys counted since the last `keep`, taken back by `undo`.
    unkept: Vec<(String, String)>,
}

impl Attempts {
    /// Rebuilds the counts from the bytes of a journal; unreadable lines count nothing.
    pub(crate) fn from_journal(data: &[u8]) -> Self {
        let mut attempts = Self::default();
        for line in data.split(|b| *b == b'\n') {
            if let Ok((.., recorded)) = parse_line(line) {
                attempts.count(recorded.event());
            }
        }
        attempts.keep();
        attempts
    }

    fn count(&mut self, event: &Event) {
        if let Some(unit) = &event.unit
            && event.kind == RUN_QUEUED
        {
            let key = (event.project.clone(), unit.clone());
            *self.counts.entry(key.clone()).or_default() += 1;
            self.unkept.push(key);
        }
    }

    /// Counts the event and sets its attempt, unless the writer already set one.
    pub(crate) fn stamp(&mut self, event: &mut Event) {
        self.count(event);
        if let Some(unit) = &event.unit
            && event.attempt.is_none()
        {
            let key = (event.project.clone(), unit.clone());
            event.attempt = self.counts.get(&key).copied();
        }
    }

    /// Makes the counts so far permanent.
    pub(crate) fn keep(&mut self) {
        self.unkept.clear();
    }

    /// Takes back what was counted since the last `keep`.
    pub(crate) fn undo(&mut self) {
        for key in self.unkept.drain(..) {
            if let Some(count) = self.counts.get_mut(&key) {
                *count -= 1;
                if *count == 0 {
                    self.counts.remove(&key);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::write::Journal;

    fn ev(kind: &str, project: &str, unit: Option<&str>) -> Event {
        let v =
            serde_json::json!({"seq": 1, "kind": kind, "project": project, "unit": unit, "who": {"role": "program"}});
        serde_json::from_value(v).unwrap()
    }

    fn put(j: &mut Journal, kind: &str, project: &str, unit: Option<&str>) -> Option<u32> {
        j.append(ev(kind, project, unit)).unwrap().event().attempt
    }

    #[test]
    fn two_attempts_of_one_unit_across_a_reopen() {
        let dir = TestDir::new("stamp", "reopen");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        assert_eq!(put(&mut j, "unit_started", "p", Some("U-1")), None);
        assert_eq!(put(&mut j, RUN_QUEUED, "p", Some("U-1")), Some(1));
        assert_eq!(put(&mut j, "run_finished", "p", Some("U-1")), Some(1));
        assert_eq!(put(&mut j, RUN_QUEUED, "p", None), None);
        drop(j);
        let mut j = Journal::open(&path).unwrap();
        assert_eq!(put(&mut j, "run_finished", "p", Some("U-1")), Some(1));
        assert_eq!(put(&mut j, RUN_QUEUED, "p", Some("U-1")), Some(2));
        let mut set = ev("run_finished", "p", Some("U-1"));
        set.attempt = Some(7);
        assert_eq!(j.append(set).unwrap().event().attempt, Some(7));
        let out = crate::read::read_all(&path).unwrap();
        let stored: Vec<_> = out.events.iter().map(|r| r.event().attempt).collect();
        assert_eq!(stored, [None, Some(1), Some(1), None, Some(1), Some(2), Some(7)]);
    }

    #[test]
    fn same_unit_id_in_two_projects_counts_apart() {
        let dir = TestDir::new("stamp", "projects");
        let mut j = Journal::open(&dir.join("j.jsonl")).unwrap();
        assert_eq!(put(&mut j, RUN_QUEUED, "a", Some("U-1")), Some(1));
        assert_eq!(put(&mut j, "unit_started", "b", Some("U-1")), None);
        assert_eq!(put(&mut j, RUN_QUEUED, "a", Some("U-1")), Some(2));
        assert_eq!(put(&mut j, RUN_QUEUED, "b", Some("U-1")), Some(1));
    }

    #[test]
    fn rolled_back_batch_does_not_count() {
        let dir = TestDir::new("stamp", "rollback");
        let mut j = Journal::open(&dir.join("j.jsonl")).unwrap();
        j.append_batch(vec![ev(RUN_QUEUED, "p", Some("U-1"))]).unwrap();
        j.begin_batch();
        assert_eq!(put(&mut j, RUN_QUEUED, "p", Some("U-1")), Some(2));
        assert_eq!(put(&mut j, RUN_QUEUED, "p", Some("U-2")), Some(1));
        j.rollback_batch();
        assert_eq!(put(&mut j, "run_finished", "p", Some("U-1")), Some(1));
        assert_eq!(put(&mut j, "run_finished", "p", Some("U-2")), None);
        j.begin_batch();
        put(&mut j, RUN_QUEUED, "p", Some("U-1"));
        // A batch left open is discarded by the next one.
        j.begin_batch();
        assert_eq!(put(&mut j, RUN_QUEUED, "p", Some("U-1")), Some(2));
        j.commit_batch().unwrap();
        j.rollback_batch();
        assert_eq!(put(&mut j, "run_finished", "p", Some("U-1")), Some(2));
    }
}
