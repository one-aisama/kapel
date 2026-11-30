//! Run record and the run list in arrival order (R-065, R-069).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::run::{ProjectId, RequirementError, Requirements, RunId, RunKind};

/// One queued run. `enqueued_at` is plain seconds given by the caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Run {
    pub id: RunId,
    pub project: ProjectId,
    pub kind: RunKind,
    pub requirements: Requirements,
    pub enqueued_at: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRun {
    id: RunId,
    project: ProjectId,
    kind: RunKind,
    requirements: Box<serde_json::value::RawValue>,
    enqueued_at: u64,
}

impl Run {
    /// Reads a run from JSON; requirements go through `Requirements::from_json`.
    pub fn from_json(text: &str) -> Result<Self, RequirementError> {
        let raw: RawRun = serde_json::from_str(text).map_err(|e| RequirementError::Invalid(e.to_string()))?;
        Ok(Self {
            id: raw.id,
            project: raw.project,
            kind: raw.kind,
            requirements: Requirements::from_json(raw.requirements.get())?,
            enqueued_at: raw.enqueued_at,
        })
    }
}

/// Waiting runs in arrival order, plus started runs.
#[derive(Debug, Default)]
pub struct RunList {
    pub(crate) runs: Vec<Run>,
    /// Started runs with the device each one is on.
    pub(crate) running: BTreeMap<RunId, (Run, String)>,
    /// Devices a run should avoid on its next try (they were lost under it); a preference,
    /// not a ban: `start` ignores it.
    pub(crate) excluded: BTreeMap<RunId, Vec<String>>,
}

impl RunList {
    pub fn enqueue(&mut self, run: Run) {
        self.runs.push(run);
    }

    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// A returned, re-confirmed device takes work again: no waiting run avoids it.
    pub fn device_back(&mut self, device: &str) {
        for names in self.excluded.values_mut() {
            names.retain(|n| n != device);
        }
        self.excluded.retain(|_, names| !names.is_empty());
    }

    /// Drops a run wherever it is (waiting, started, excluded); true when it was found.
    pub fn cancel(&mut self, id: RunId) -> bool {
        let before = self.runs.len();
        self.runs.retain(|r| r.id != id);
        let waiting = self.runs.len() != before;
        let started = self.running.remove(&id).is_some();
        let excluded = self.excluded.remove(&id).is_some();
        waiting || started || excluded
    }

    /// Device names to pass as `exclude` to `place` for this run.
    pub fn excluded_devices(&self, id: RunId) -> &[String] {
        self.excluded.get(&id).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: u64, project: &str, kind: RunKind, programs: &[&str]) -> Run {
        Run {
            id: RunId(id),
            project: ProjectId(project.to_owned()),
            kind,
            requirements: Requirements {
                programs: programs.iter().map(|p| (*p).to_owned()).collect(),
                ..Requirements::default()
            },
            enqueued_at: 100 + id,
        }
    }

    #[test]
    fn three_runs_keep_arrival_order_with_their_fields() {
        let all = [
            run(1, "alpha", RunKind::Short, &["git"]),
            run(2, "beta", RunKind::Long, &[]),
            run(3, "gamma", RunKind::HoldsOtherWork, &["cargo"]),
        ];
        let mut list = RunList::default();
        for r in &all {
            list.enqueue(r.clone());
        }
        assert_eq!(list.runs(), &all);
    }

    #[test]
    fn run_round_trips_through_json() {
        let r = run(7, "alpha", RunKind::Long, &["cargo", "git"]);
        let back = serde_json::to_string(&r)
            .map_err(|e| e.to_string())
            .and_then(|t| Run::from_json(&t).map_err(|e| format!("{e:?}")));
        assert_eq!(back, Ok(r));
    }

    #[test]
    fn reading_a_run_uses_requirements_semantics() {
        let head = r#"{"id":1,"project":"p","kind":"short","enqueued_at":5,"requirements":"#;
        let bad = Run::from_json(&format!("{head}{{\"gpu\":1}}}}"));
        assert_eq!(bad, Err(RequirementError::Unknown { field: "gpu".into() }));
        let ok = Run::from_json(&format!("{head}{{\"programs\":[\"git\",\"cargo\",\"git\"]}}}}"));
        assert_eq!(
            ok.map(|r| r.requirements.programs),
            Ok(vec!["cargo".to_owned(), "git".to_owned()])
        );
        assert!(Run::from_json(&format!("{head}[]}}")).is_err());
        assert!(Run::from_json(&format!("{head}{{\"os\":\"linux\",\"os\":\"windows\"}}}}")).is_err());
    }

    #[test]
    fn cancel_removes_a_waiting_run_and_its_excluded_entry() {
        let mut list = RunList::default();
        list.enqueue(run(1, "alpha", RunKind::Short, &[]));
        list.enqueue(run(2, "beta", RunKind::Short, &[]));
        list.excluded.insert(RunId(1), vec!["d1".to_owned()]);
        assert!(list.cancel(RunId(1)));
        assert_eq!(list.runs().iter().map(|r| r.id).collect::<Vec<_>>(), vec![RunId(2)]);
        assert!(list.excluded_devices(RunId(1)).is_empty());
        assert!(list.excluded.is_empty());
    }

    #[test]
    fn cancel_removes_a_started_run() {
        let mut list = RunList::default();
        list.running
            .insert(RunId(3), (run(3, "alpha", RunKind::Long, &[]), "d1".to_owned()));
        assert!(list.cancel(RunId(3)));
        assert!(list.running.is_empty());
    }

    #[test]
    fn cancel_of_an_unknown_id_changes_nothing() {
        let mut list = RunList::default();
        list.enqueue(run(1, "alpha", RunKind::Short, &[]));
        assert!(!list.cancel(RunId(9)));
        assert_eq!(list.runs().len(), 1);
    }
}
