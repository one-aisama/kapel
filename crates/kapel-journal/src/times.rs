//! Open runs and the three times set on the entry that ends a run (R-100).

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
    /// Takes an event written at `at_ms` into memory; gives the times of the run it ends.
    pub(crate) fn note(&mut self, event: &Event, at_ms: u64) -> Option<Times> {
        let key = || Some((event.project.clone(), event.run.clone()?));
        let (queued_ms, started_ms) = match event.kind.as_str() {
            "run_queued" => {
                self.change(key()?).0 = Some(at_ms);
                return None;
            }
            "run_started" => {
                self.change(key()?).1 = Some(at_ms);
                return None;
            }
            "run_returned" => {
                self.requeue(&number(event)?);
                return None;
            }
            "run_finished" => self.end(key()?),
            "run_cancelled" => match number(event) {
                Some(run) => self.end((event.project.clone(), run)),
                None => Open::default(),
            },
            _ => return None,
        };
        Some(Times {
            queued_ms,
            started_ms,
            finished_ms: at_ms,
        })
    }

    /// The open run of `key`, opened if needed, to be changed.
    fn change(&mut self, key: Key) -> &mut Open {
        self.replaced.push((key.clone(), self.open.get(&key).copied()));
        self.open.entry(key).or_default()
    }

    /// Forgets the run of `key`; gives what was known of it.
    fn end(&mut self, key: Key) -> Open {
        let before = self.open.remove(&key);
        self.replaced.push((key, before));
        before.unwrap_or_default()
    }

    /// Forgets the started time of the run with this number in every project.
    fn requeue(&mut self, run: &str) {
        for (key, open) in self.open.iter_mut().filter(|(key, _)| key.1 == run) {
            self.replaced.push((key.clone(), Some(*open)));
            open.1 = None;
        }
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

/// The run number of an event: the envelope run, else the number `data.run`.
fn number(event: &Event) -> Option<String> {
    let numbered = || Some(event.data.as_ref()?.get("run")?.as_u64()?.to_string());
    event.run.clone().or_else(numbered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::write::Journal;

    fn put(j: &mut Journal, kind: &str) -> (u64, Option<Times>) {
        send(j, "p", kind, serde_json::json!({"run": "r1"}))
    }

    /// Writes an event of `project`; `more` holds the other fields of the envelope.
    fn send(j: &mut Journal, project: &str, kind: &str, more: serde_json::Value) -> (u64, Option<Times>) {
        let mut v = more;
        v["seq"] = 1.into();
        v["kind"] = kind.into();
        v["project"] = project.into();
        v["who"] = serde_json::json!({"role": "program"});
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

    #[test]
    fn cancelled_run_ends_by_envelope_run_or_data_run() {
        let dir = TestDir::new("times", "cancelled");
        let mut j = Journal::open(&dir.join("j.jsonl")).unwrap();
        for more in [serde_json::json!({"run": "7"}), serde_json::json!({"data": {"run": 7}})] {
            let run = serde_json::json!({"run": "7"});
            let (queued, _) = send(&mut j, "p", "run_queued", run.clone());
            let (started, _) = send(&mut j, "p", "run_started", run.clone());
            let (finished, times) = send(&mut j, "p", "run_cancelled", more);
            let all = Times {
                queued_ms: Some(queued),
                started_ms: Some(started),
                finished_ms: finished,
            };
            assert_eq!(times, Some(all));
            let again = send(&mut j, "p", "run_finished", run).1.unwrap();
            assert_eq!((again.queued_ms, again.started_ms), (None, None));
        }
    }

    #[test]
    fn cancelled_run_without_a_number_gets_the_finished_time_only() {
        let dir = TestDir::new("times", "unnumbered");
        let mut j = Journal::open(&dir.join("j.jsonl")).unwrap();
        put(&mut j, "run_queued");
        let (finished, times) = send(&mut j, "p", "run_cancelled", serde_json::json!({"data": {}}));
        let only = Times {
            queued_ms: None,
            started_ms: None,
            finished_ms: finished,
        };
        assert_eq!(times, Some(only));
    }

    #[test]
    fn returned_run_is_not_started_in_any_project() {
        let dir = TestDir::new("times", "returned");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        let run = serde_json::json!({"run": "2"});
        let mut queued = Vec::new();
        for project in ["p", "q"] {
            queued.push(send(&mut j, project, "run_queued", run.clone()).0);
            send(&mut j, project, "run_started", run.clone());
        }
        put(&mut j, "run_started");
        let (_, none) = send(&mut j, "", "run_returned", serde_json::json!({"data": {"run": 2}}));
        assert_eq!(none, None);
        // The return is remembered across a reopen.
        drop(j);
        let mut j = Journal::open(&path).unwrap();
        for (project, queued) in ["p", "q"].into_iter().zip(queued) {
            let times = send(&mut j, project, "run_finished", run.clone()).1.unwrap();
            assert_eq!((times.queued_ms, times.started_ms), (Some(queued), None));
        }
        assert!(put(&mut j, "run_finished").1.unwrap().started_ms.is_some());
    }

    #[test]
    fn rolled_back_return_and_cancel_keep_the_run() {
        let dir = TestDir::new("times", "return-rollback");
        let mut j = Journal::open(&dir.join("j.jsonl")).unwrap();
        let (queued, _) = put(&mut j, "run_queued");
        let (started, _) = put(&mut j, "run_started");
        j.begin_batch();
        put(&mut j, "run_returned");
        put(&mut j, "run_cancelled");
        j.rollback_batch();
        let times = put(&mut j, "run_finished").1.unwrap();
        assert_eq!((times.queued_ms, times.started_ms), (Some(queued), Some(started)));
    }
}
