//! Open runs, active items, gates, sessions and merges, and the times set on the entry that ends each (R-100).

use crate::event::{Event, Times};
use crate::state::STATUS_KIND;
use std::collections::HashMap;

/// What can be open.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    /// (project, envelope run).
    Run(String, String),
    /// (project, `data.kind`, `data.id`) of an active item.
    Active(String, String, String),
    /// (project, unit, commit) of the tests of a unit gate.
    Gate(String, String, String),
    /// (project, session number) of a created session.
    Session(String, String),
    /// (project, unit) of a unit in the merge queue.
    Merge(String, String),
}

/// Journal times of an open entry: queued, started.
type Open = (Option<u64>, Option<u64>);

/// What the journal remembers of the runs, active items, gates, sessions and merges not ended yet.
#[derive(Debug, Default)]
pub(crate) struct OpenRuns {
    open: HashMap<Key, Open>,
    /// Keys changed since the last `keep`, each with what it held before.
    replaced: Vec<(Key, Option<Open>)>,
}

impl OpenRuns {
    /// Takes an event written at `at_ms` into memory; gives the times of the entry it ends.
    pub(crate) fn note(&mut self, event: &Event, at_ms: u64) -> Option<Times> {
        let key = || Some(Key::Run(event.project.clone(), event.run.clone()?));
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
                Some(run) => self.end(Key::Run(event.project.clone(), run)),
                None => Open::default(),
            },
            "active_started" => {
                self.change(active(event)?).1 = Some(at_ms);
                return None;
            }
            "active_ended" => active(event).map(|key| self.end(key)).unwrap_or_default(),
            "gate_tests_planned" => {
                // A new plan is a new gate run: nothing of it has started.
                *self.change(gate(event)?) = (Some(at_ms), None);
                return None;
            }
            "gate_test_started" => {
                self.change(gate(event)?).1.get_or_insert(at_ms);
                return None;
            }
            "gate_tests_finished" => gate(event).map(|key| self.end(key)).unwrap_or_default(),
            "session_created" => {
                self.change(session(event)?).1 = Some(at_ms);
                return None;
            }
            // A session that broke off may still be dropped: it stays known.
            "session_broke_off" => session(event)
                .and_then(|key| self.open.get(&key).copied())
                .unwrap_or_default(),
            "session_dropped" => session(event).map(|key| self.end(key)).unwrap_or_default(),
            STATUS_KIND => {
                if event.data.as_ref()?.get("status")?.as_str()? == "in_merge_queue" {
                    *self.change(merge(&event.project, event.unit.as_deref()?)) = (Some(at_ms), None);
                }
                return None;
            }
            // A unit that left the queue is no longer being merged.
            "queue_left" => {
                self.end(merge(&event.project, event.unit.as_deref()?));
                return None;
            }
            "main_move_started" => {
                let units = event.data.as_ref()?.get("units")?.as_array()?;
                for unit in units.iter().filter_map(|unit| unit.as_str()) {
                    let key = merge(&event.project, unit);
                    if self.open.contains_key(&key) {
                        // A move tried again replaces the start of the one before.
                        self.change(key).1 = Some(at_ms);
                    }
                }
                return None;
            }
            "merge_finished" => (event.unit.as_deref())
                .map(|unit| self.end(merge(&event.project, unit)))
                .unwrap_or_default(),
            _ => return None,
        };
        Some(Times {
            queued_ms,
            started_ms,
            finished_ms: at_ms,
        })
    }

    /// The open entry of `key`, opened if needed, to be changed.
    fn change(&mut self, key: Key) -> &mut Open {
        self.replaced.push((key.clone(), self.open.get(&key).copied()));
        self.open.entry(key).or_default()
    }

    /// Forgets the entry of `key`; gives what was known of it.
    fn end(&mut self, key: Key) -> Open {
        let before = self.open.remove(&key);
        self.replaced.push((key, before));
        before.unwrap_or_default()
    }

    /// Forgets the started time of the run with this number in every project.
    fn requeue(&mut self, run: &str) {
        let numbered = |key: &Key| matches!(key, Key::Run(_, number) if number == run);
        for (key, open) in self.open.iter_mut().filter(|(key, _)| numbered(key)) {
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

/// The key of the active item an event is about: `data.kind` and `data.id`.
fn active(event: &Event) -> Option<Key> {
    let text = |name| Some(event.data.as_ref()?.get(name)?.as_str()?.to_owned());
    Some(Key::Active(event.project.clone(), text("kind")?, text("id")?))
}

/// The key of the gate tests an event is about: its unit and commit.
fn gate(event: &Event) -> Option<Key> {
    let (unit, commit) = (event.unit.clone()?, event.commit.clone()?);
    Some(Key::Gate(event.project.clone(), unit, commit))
}

/// The key of the session an event is about: `who.session`, else `data.session`.
fn session(event: &Event) -> Option<Key> {
    let in_data = || event.data.as_ref()?.get("session")?.as_str().map(str::to_owned);
    let number = event.who.session.clone().or_else(in_data)?;
    Some(Key::Session(event.project.clone(), number))
}

/// The key of the merge of a unit.
fn merge(project: &str, unit: &str) -> Key {
    Key::Merge(project.to_owned(), unit.to_owned())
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
        if v["who"].is_null() {
            v["who"] = serde_json::json!({"role": "program"});
        }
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

    #[test]
    fn ended_active_item_gets_its_started_time_and_is_forgotten() {
        let dir = TestDir::new("times", "active");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        let item = serde_json::json!({"data": {"kind": "line", "id": "1"}});
        let (started, none) = send(&mut j, "p", "active_started", item.clone());
        assert_eq!(none, None);
        drop(j);
        let mut j = Journal::open(&path).unwrap();
        // Another project, kind or id is another item.
        for (project, kind, id) in [("q", "line", "1"), ("p", "run", "1"), ("p", "line", "2")] {
            let other = serde_json::json!({"data": {"kind": kind, "id": id}});
            let times = send(&mut j, project, "active_ended", other).1.unwrap();
            assert_eq!(times.started_ms, None);
        }
        j.begin_batch();
        send(&mut j, "p", "active_ended", item.clone());
        j.rollback_batch();
        let (finished, times) = send(&mut j, "p", "active_ended", item.clone());
        let both = Times {
            queued_ms: None,
            started_ms: Some(started),
            finished_ms: finished,
        };
        assert_eq!(times, Some(both));
        let again = send(&mut j, "p", "active_ended", item).1.unwrap();
        assert_eq!(again.started_ms, None);
    }

    #[test]
    fn finished_gate_tests_get_all_three_times_and_are_forgotten() {
        let dir = TestDir::new("times", "gate");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        let tests = serde_json::json!({"unit": "U-1", "commit": "c1"});
        let (queued, none) = send(&mut j, "p", "gate_tests_planned", tests.clone());
        assert_eq!(none, None);
        let (started, none) = send(&mut j, "p", "gate_test_started", tests.clone());
        assert_eq!(none, None);
        // A later test does not move the start.
        std::thread::sleep(std::time::Duration::from_millis(5));
        send(&mut j, "p", "gate_test_started", tests.clone());
        drop(j);
        let mut j = Journal::open(&path).unwrap();
        // Another project, unit or commit is another gate.
        for (project, unit, commit) in [("q", "U-1", "c1"), ("p", "U-2", "c1"), ("p", "U-1", "c2")] {
            let other = serde_json::json!({"unit": unit, "commit": commit});
            let times = send(&mut j, project, "gate_tests_finished", other).1.unwrap();
            assert_eq!((times.queued_ms, times.started_ms), (None, None));
        }
        j.begin_batch();
        send(&mut j, "p", "gate_tests_finished", tests.clone());
        j.rollback_batch();
        let (finished, times) = send(&mut j, "p", "gate_tests_finished", tests.clone());
        let all = Times {
            queued_ms: Some(queued),
            started_ms: Some(started),
            finished_ms: finished,
        };
        assert_eq!(times, Some(all));
        let again = send(&mut j, "p", "gate_tests_finished", tests).1.unwrap();
        assert_eq!((again.queued_ms, again.started_ms), (None, None));
    }

    #[test]
    fn broken_off_and_dropped_sessions_get_the_created_time() {
        let dir = TestDir::new("times", "session");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        let by_who = serde_json::json!({"who": {"role": "executor", "session": "1"}});
        let by_data = serde_json::json!({"data": {"session": "1"}});
        let (started, none) = send(&mut j, "p", "session_created", by_who.clone());
        assert_eq!(none, None);
        drop(j);
        let mut j = Journal::open(&path).unwrap();
        // Another project or number is another session; without a number nothing is known.
        let other = serde_json::json!({"data": {"session": "2"}});
        for (project, more) in [("q", by_data.clone()), ("p", other), ("p", serde_json::json!({}))] {
            for kind in ["session_broke_off", "session_dropped"] {
                let (finished, times) = send(&mut j, project, kind, more.clone());
                let only = Times {
                    queued_ms: None,
                    started_ms: None,
                    finished_ms: finished,
                };
                assert_eq!(times, Some(only));
            }
        }
        for (kind, more) in [("session_broke_off", by_data), ("session_dropped", by_who.clone())] {
            let (finished, times) = send(&mut j, "p", kind, more);
            let both = Times {
                queued_ms: None,
                started_ms: Some(started),
                finished_ms: finished,
            };
            assert_eq!(times, Some(both));
        }
        let again = send(&mut j, "p", "session_dropped", by_who).1.unwrap();
        assert_eq!(again.started_ms, None);
    }

    #[test]
    fn finished_merge_gets_all_three_times_and_is_forgotten() {
        let dir = TestDir::new("times", "merge");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        let unit = serde_json::json!({"unit": "U-1"});
        let status = |status: &str| serde_json::json!({"unit": "U-1", "data": {"status": status}});
        let moved = |units: &[&str]| serde_json::json!({"data": {"units": units}});
        // A move before the unit is queued is not its start.
        send(&mut j, "p", "main_move_started", moved(&["U-1"]));
        send(&mut j, "p", "status", status("in_merge_queue"));
        send(&mut j, "p", "main_move_started", moved(&["U-1"]));
        // The latest queueing counts, and other statuses do not.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let (queued, none) = send(&mut j, "p", "status", status("in_merge_queue"));
        assert_eq!(none, None);
        send(&mut j, "p", "status", status("merged"));
        send(&mut j, "p", "main_move_started", moved(&["U-2"]));
        send(&mut j, "q", "main_move_started", moved(&["U-1"]));
        let before = send(&mut j, "q", "merge_finished", unit.clone()).1.unwrap();
        assert_eq!((before.queued_ms, before.started_ms), (None, None));
        j.begin_batch();
        send(&mut j, "p", "main_move_started", moved(&["U-1"]));
        j.rollback_batch();
        j.begin_batch();
        let unstarted = send(&mut j, "p", "merge_finished", unit.clone()).1.unwrap();
        assert_eq!((unstarted.queued_ms, unstarted.started_ms), (Some(queued), None));
        j.rollback_batch();
        let (started, none) = send(&mut j, "p", "main_move_started", moved(&["U-2", "U-1"]));
        assert_eq!(none, None);
        drop(j);
        let mut j = Journal::open(&path).unwrap();
        let (finished, times) = send(&mut j, "p", "merge_finished", unit.clone());
        let all = Times {
            queued_ms: Some(queued),
            started_ms: Some(started),
            finished_ms: finished,
        };
        assert_eq!(times, Some(all));
        let (finished, again) = send(&mut j, "p", "merge_finished", unit);
        let only = Times {
            queued_ms: None,
            started_ms: None,
            finished_ms: finished,
        };
        assert_eq!(again, Some(only));
    }

    #[test]
    fn unit_that_left_the_queue_keeps_no_merge_times() {
        let dir = TestDir::new("times", "left");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        let unit = serde_json::json!({"unit": "U-1"});
        let status = serde_json::json!({"unit": "U-1", "data": {"status": "in_merge_queue"}});
        let moved = serde_json::json!({"data": {"units": ["U-1"]}});
        let (queued, _) = send(&mut j, "p", "status", status.clone());
        // Another project or unit leaving does not touch the entry.
        send(&mut j, "q", "queue_left", unit.clone());
        send(&mut j, "p", "queue_left", serde_json::json!({"unit": "U-2"}));
        j.begin_batch();
        send(&mut j, "p", "queue_left", unit.clone());
        j.rollback_batch();
        j.begin_batch();
        let kept = send(&mut j, "p", "merge_finished", unit.clone()).1.unwrap();
        assert_eq!((kept.queued_ms, kept.started_ms), (Some(queued), None));
        j.rollback_batch();
        send(&mut j, "p", "main_move_started", moved.clone());
        let (_, none) = send(&mut j, "p", "queue_left", unit.clone());
        assert_eq!(none, None);
        // The removal is rebuilt from the file.
        drop(j);
        let mut j = Journal::open(&path).unwrap();
        send(&mut j, "p", "main_move_started", moved.clone());
        let (finished, times) = send(&mut j, "p", "merge_finished", unit.clone());
        let only = Times {
            queued_ms: None,
            started_ms: None,
            finished_ms: finished,
        };
        assert_eq!(times, Some(only));
        send(&mut j, "p", "queue_left", unit.clone());
        let (queued, _) = send(&mut j, "p", "status", status);
        let (started, _) = send(&mut j, "p", "main_move_started", moved);
        let times = send(&mut j, "p", "merge_finished", unit).1.unwrap();
        assert_eq!((times.queued_ms, times.started_ms), (Some(queued), Some(started)));
    }
}
