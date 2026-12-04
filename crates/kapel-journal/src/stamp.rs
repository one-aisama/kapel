//! Fields the journal fills in itself: the attempt of a unit, harness version and run times (R-100).

use crate::event::{Event, Times};
use crate::read::parse_line;
use crate::times::OpenRuns;
use kapel_model::EnvValue;
use std::collections::HashMap;

const RUN_QUEUED: &str = "run_queued";
const SESSION_INIT: &str = "session_init";

/// What the journal remembers of the events so far.
#[derive(Debug, Default)]
pub(crate) struct Stamps {
    /// Counts of `run_queued` events by (project, unit).
    counts: HashMap<(String, String), u32>,
    /// Keys counted since the last `keep`, taken back by `undo`.
    unkept: Vec<(String, String)>,
    /// Harness versions by (project, session).
    versions: HashMap<(String, String), String>,
    /// Keys given a version since the last `keep`, each with the version it had before.
    replaced: Vec<((String, String), Option<String>)>,
    /// Runs not finished yet.
    runs: OpenRuns,
}

impl Stamps {
    /// Rebuilds the memory from the bytes of a journal; unreadable lines add nothing.
    pub(crate) fn from_journal(data: &[u8]) -> Self {
        let mut stamps = Self::default();
        for line in data.split(|b| *b == b'\n') {
            if let Ok((.., recorded)) = parse_line(line) {
                stamps.count(recorded.event());
                stamps.learn(recorded.event());
                stamps.runs.note(recorded.event(), recorded.at_ms());
            }
        }
        stamps.keep();
        stamps
    }

    /// Remembers the harness version a `session_init` event gives for its session.
    fn learn(&mut self, event: &Event) {
        if event.kind == SESSION_INIT
            && let Some(session) = &event.who.session
            && let Some(version) = event.data.as_ref().and_then(|d| d["version"].as_str())
        {
            let key = (event.project.clone(), session.clone());
            let before = self.versions.insert(key.clone(), version.to_owned());
            self.replaced.push((key, before));
        }
    }

    /// Adds the known version of the session to a harness name that has none yet.
    fn add_version(&self, event: &mut Event) {
        if let Some(session) = &event.who.session
            && let Some(EnvValue::Value(name)) = &mut event.who.env
            && !name.contains(' ')
            && let Some(version) = self.versions.get(&(event.project.clone(), session.clone()))
        {
            *name = format!("{name} {version}");
        }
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

    /// Takes the event into memory, then sets its harness version and, unless the writer already
    /// set one, its attempt. Gives the times of the run the event finishes, if it finishes one.
    pub(crate) fn stamp(&mut self, event: &mut Event, at_ms: u64) -> Option<Times> {
        self.learn(event);
        self.add_version(event);
        self.count(event);
        if let Some(unit) = &event.unit
            && event.attempt.is_none()
        {
            let key = (event.project.clone(), unit.clone());
            event.attempt = self.counts.get(&key).copied();
        }
        self.runs.note(event, at_ms)
    }

    /// Makes the memory so far permanent.
    pub(crate) fn keep(&mut self) {
        self.unkept.clear();
        self.replaced.clear();
        self.runs.keep();
    }

    /// Takes back what was remembered since the last `keep`.
    pub(crate) fn undo(&mut self) {
        self.runs.undo();
        // Newest first: the oldest earlier version is restored last.
        for (key, before) in self.replaced.drain(..).rev() {
            match before {
                Some(version) => self.versions.insert(key, version),
                None => self.versions.remove(&key),
            };
        }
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

    fn said(kind: &str, project: &str, session: &str, version: Option<&str>) -> Event {
        let mut event = ev(kind, project, None);
        event.who.session = Some(session.into());
        event.who.env = Some(EnvValue::Value("harness".into()));
        event.data = version.map(|v| serde_json::json!({"version": v}));
        event
    }

    fn env_of(j: &mut Journal, event: Event) -> String {
        match &j.append(event).unwrap().event().who.env {
            Some(EnvValue::Value(name)) => name.clone(),
            other => format!("{other:?}"),
        }
    }

    fn later(j: &mut Journal, project: &str, session: &str) -> String {
        env_of(j, said("k", project, session, None))
    }

    #[test]
    fn version_is_added_to_the_session_init_and_later_events_only() {
        let dir = TestDir::new("stamp", "version");
        let mut j = Journal::open(&dir.join("j.jsonl")).unwrap();
        assert_eq!(later(&mut j, "p", "s1"), "harness");
        assert_eq!(
            env_of(&mut j, said(SESSION_INIT, "p", "s1", Some("2.1"))),
            "harness 2.1"
        );
        assert_eq!(later(&mut j, "p", "s1"), "harness 2.1");
        let mut named = said("k", "p", "s1", None);
        named.who.env = Some(EnvValue::Value("other 9".into()));
        assert_eq!(env_of(&mut j, named), "other 9");
        let out = crate::read::read_all(&dir.join("j.jsonl")).unwrap();
        let first = &out.events[0].event().who.env;
        assert_eq!(first, &Some(EnvValue::Value("harness".into())));
    }

    #[test]
    fn version_survives_a_reopen() {
        let dir = TestDir::new("stamp", "version-reopen");
        let path = dir.join("j.jsonl");
        let mut j = Journal::open(&path).unwrap();
        j.append(said(SESSION_INIT, "p", "s1", Some("2.1"))).unwrap();
        drop(j);
        let mut j = Journal::open(&path).unwrap();
        assert_eq!(later(&mut j, "p", "s1"), "harness 2.1");
    }

    #[test]
    fn other_sessions_and_projects_keep_the_bare_name() {
        let dir = TestDir::new("stamp", "version-others");
        let mut j = Journal::open(&dir.join("j.jsonl")).unwrap();
        j.append(said(SESSION_INIT, "p", "s1", Some("2.1"))).unwrap();
        assert_eq!(env_of(&mut j, said(SESSION_INIT, "p", "s2", None)), "harness");
        assert_eq!(later(&mut j, "p", "s2"), "harness");
        assert_eq!(later(&mut j, "q", "s1"), "harness");
    }

    #[test]
    fn rolled_back_batch_restores_the_versions() {
        let dir = TestDir::new("stamp", "version-rollback");
        let mut j = Journal::open(&dir.join("j.jsonl")).unwrap();
        j.append(said(SESSION_INIT, "p", "s1", Some("1"))).unwrap();
        j.begin_batch();
        j.append(said(SESSION_INIT, "p", "s1", Some("2"))).unwrap();
        j.append(said(SESSION_INIT, "p", "s1", Some("3"))).unwrap();
        j.append(said(SESSION_INIT, "p", "s2", Some("4"))).unwrap();
        j.rollback_batch();
        assert_eq!(later(&mut j, "p", "s1"), "harness 1");
        assert_eq!(later(&mut j, "p", "s2"), "harness");
    }
}
