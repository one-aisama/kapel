//! Open runs and the three times set on the entry that finishes a run (R-100).

use crate::event::{Event, Times};
use std::collections::HashMap;

/// (project, envelope run).
type Key = (String, String);

/// Journal times of an open run: queued, started.
type Open = (Option<u64>, Option<u64>);

/// What the journal remembers of the runs not finished yet.
#[derive(Debug, Default)]
pub(crate) struct OpenRuns {
    open: HashMap<Key, Open>,
    /// Keys changed since the last `keep`, each with what it held before.
    replaced: Vec<(Key, Option<Open>)>,
}

impl OpenRuns {
    /// Takes an event written at `at_ms` into memory; gives the times of the run it finishes.
    pub(crate) fn note(&mut self, event: &Event, at_ms: u64) -> Option<Times> {
        let key = (event.project.clone(), event.run.clone()?);
        let before = self.open.get(&key).copied();
        match event.kind.as_str() {
            "run_queued" => self.open.entry(key.clone()).or_default().0 = Some(at_ms),
            "run_started" => self.open.entry(key.clone()).or_default().1 = Some(at_ms),
            "run_finished" => {
                let (queued_ms, started_ms) = self.open.remove(&key).unwrap_or_default();
                self.replaced.push((key, before));
                return Some(Times {
                    queued_ms,
                    started_ms,
                    finished_ms: at_ms,
                });
            }
            _ => return None,
        }
        self.replaced.push((key, before));
        None
    }

    /// Makes the memory so far permanent.
    pub(crate) fn keep(&mut self) {
        self.replaced.clear();
    }

    /// Takes back what was remembered since the last `keep`.
    pub(crate) fn undo(&mut self) {
        // Newest first: the oldest earlier state is restored last.
        for (key, before) in self.replaced.drain(..).rev() {
            match before {
                Some(open) => self.open.insert(key, open),
                None => self.open.remove(&key),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::write::Journal;

    fn put(j: &mut Journal, kind: &str) -> (u64, Option<Times>) {
        let v = serde_json::json!({"seq": 1, "kind": kind, "project": "p", "run": "r1", "who": {"role": "program"}});
        let recorded = j.append(serde_json::from_value(v).unwrap()).unwrap();
        (recorded.at_ms(), recorded.times().cloned())
    }

    #[test]
    fn finished_run_gets_all_three_times_and_is_forgotten() {
        let dir = TestDir::new("times", "all");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        let (queued, none) = put(&mut j, "run_queued");
        assert_eq!(none, None);
        let (started, none) = put(&mut j, "run_started");
        assert_eq!(none, None);
        // The open run is rebuilt from the file.
        drop(j);
        let mut j = Journal::open(&path).unwrap();
        let (finished, times) = put(&mut j, "run_finished");
        let all = Times {
            queued_ms: Some(queued),
            started_ms: Some(started),
            finished_ms: finished,
        };
        assert_eq!(times, Some(all.clone()));
        let (_, again) = put(&mut j, "run_finished");
        let again = again.unwrap();
        assert_eq!((again.queued_ms, again.started_ms), (None, None));
        let out = crate::read::read_all(&path).unwrap();
        assert_eq!(out.events[2].times(), Some(&all));
    }

    #[test]
    fn rolled_back_batch_leaves_no_trace() {
        let dir = TestDir::new("times", "rollback");
        let mut j = Journal::open(&dir.join("j.jsonl")).unwrap();
        let (queued, _) = put(&mut j, "run_queued");
        j.begin_batch();
        put(&mut j, "run_started");
        put(&mut j, "run_finished");
        put(&mut j, "run_queued");
        j.rollback_batch();
        let times = put(&mut j, "run_finished").1.unwrap();
        assert_eq!((times.queued_ms, times.started_ms), (Some(queued), None));
        // A run seen only inside a rolled back batch is not open.
        j.begin_batch();
        put(&mut j, "run_queued");
        put(&mut j, "run_started");
        j.rollback_batch();
        let times = put(&mut j, "run_finished").1.unwrap();
        assert_eq!((times.queued_ms, times.started_ms), (None, None));
    }

    #[test]
    fn run_never_started_has_no_started_time() {
        let dir = TestDir::new("times", "unstarted");
        let mut j = Journal::open(&dir.join("j.jsonl")).unwrap();
        let (queued, _) = put(&mut j, "run_queued");
        let times = put(&mut j, "run_finished").1.unwrap();
        assert_eq!((times.queued_ms, times.started_ms), (Some(queued), None));
    }
}
