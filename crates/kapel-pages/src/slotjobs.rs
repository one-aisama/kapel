//! Waits for a run place as waiting jobs: the busy answers of the run limiter since the current wait began (R-072).

use kapel_journal::{Event, KAPEL_WIDE, Recorded};
use kapel_link::{Job, JobKind, JobState};
use kapel_runs::local::{LIMITER_BUSY, NOT_STARTED};
use serde_json::Value;
use std::collections::BTreeMap;

const SKELETON: &str = "skeleton";

/// The project and the unit of a wait; no unit is the Skeleton step.
type Of = (String, Option<String>);

#[derive(Default)]
struct Wait {
    steps: BTreeMap<String, u64>,
    latest: String,
}

/// Puts each open wait on the job of its unit, or lists it as a waiting job of its own.
pub(crate) fn add(active: &mut Vec<Job>, events: &[Recorded]) {
    for ((project, unit), wait) in open(events) {
        let Some(since_ms) = wait.steps.values().min().copied() else {
            continue;
        };
        let reason = format!(
            "no device had a place for the run: the run limiter was busy, step {}",
            wait.latest
        );
        let mut own = active
            .iter_mut()
            .filter(|job| unit.is_some() && job.unit == unit && (job.project == project || job.project == KAPEL_WIDE));
        if let Some(job) = own.next() {
            if job.state == JobState::Waiting {
                (job.since_ms, job.waits) = (since_ms, Some(reason));
            }
            continue;
        }
        let at = active.iter().position(|job| job.since_ms > since_ms);
        let job = Job {
            project,
            id: format!("slot/{}", unit.as_deref().unwrap_or(SKELETON)),
            unit: Some(unit.unwrap_or_else(|| "Skeleton step".to_owned())),
            kind: JobKind::Run,
            state: JobState::Waiting,
            device: None,
            since_ms,
            waits: Some(reason),
            session: None,
            under: None,
        };
        active.insert(at.unwrap_or(active.len()), job);
    }
}

fn open(events: &[Recorded]) -> BTreeMap<Of, Wait> {
    let mut waits: BTreeMap<Of, Wait> = BTreeMap::new();
    for rec in events {
        follow(&mut waits, rec.event(), rec.at_ms());
    }
    waits.retain(|_, wait| !wait.steps.is_empty());
    waits
}

fn follow(waits: &mut BTreeMap<Of, Wait>, event: &Event, at_ms: u64) {
    if event.kind == "core_started" {
        waits.clear();
        return;
    }
    let data = event.data.as_ref().unwrap_or(&Value::Null);
    let unit = event.unit.clone().filter(|unit| unit != SKELETON);
    let of = (event.project.clone(), unit);
    let step = data["step"].as_str();
    match event.kind.as_str() {
        "gate_step_output" => {
            let Some(step) = step else { return };
            let output = data["output"].as_str();
            let not_started = output.and_then(|output| output.strip_prefix(NOT_STARTED));
            if not_started.is_some_and(|text| text.starts_with(LIMITER_BUSY)) {
                let wait = waits.entry(of).or_default();
                wait.steps.entry(step.to_owned()).or_insert(at_ms);
                step.clone_into(&mut wait.latest);
            } else if let Some(wait) = waits.get_mut(&of) {
                wait.steps.remove(step);
            }
        }
        "gate_tests_finished" => {
            let Some(wait) = waits.get_mut(&of) else { return };
            let tests = data["tests"].as_array().into_iter().flatten();
            for test in tests.filter(|test| !test["exit"].is_null()) {
                wait.steps.remove(test["name"].as_str().unwrap_or_default());
            }
        }
        "project_step_done" if step == Some(SKELETON) => drop(waits.remove(&(of.0, None))),
        "unit_gate_ran" | "gate_result" | "run_finished" => drop(waits.remove(&of)),
        "merged" => end_unit(waits, event),
        "status" if matches!(data["status"].as_str(), Some("done" | "merged" | "dropped")) => end_unit(waits, event),
        _ => {}
    }
}

fn end_unit(waits: &mut BTreeMap<Of, Wait>, event: &Event) {
    let any = event.project == KAPEL_WIDE;
    waits.retain(|(project, unit), _| *unit != event.unit || !(any || *project == event.project));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::jobs;
    use kapel_core::core::Core;
    use serde_json::json;
    use std::path::PathBuf;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    struct TestCore(PathBuf, Core);

    impl TestCore {
        fn new(test: &str) -> R<Self> {
            let dir = std::env::temp_dir().join(format!("kapel-slotjobs-{}-{test}", std::process::id()));
            std::fs::create_dir_all(&dir)?;
            let core = Core::open(&dir.join("journal.jsonl"))?;
            Ok(Self(dir, core))
        }

        fn put(&mut self, project: &str, kind: &str, unit: Option<&str>, data: Value) -> R {
            let value = json!({"seq": 0, "kind": kind, "project": project, "unit": unit,
                "who": {"role": "program"}, "data": data});
            self.1.record(serde_json::from_value(value)?)?;
            Ok(())
        }

        fn busy(&mut self, unit: Option<&str>, step: &str) -> R<u64> {
            let output = format!("{NOT_STARTED}{LIMITER_BUSY} (exit 78): no free memory");
            let data = json!({"step": step, "exit": null, "output": output});
            self.put("p", "gate_step_output", unit, data)?;
            Ok(self.1.events_after(0).last().map_or(0, Recorded::at_ms))
        }

        fn shown(&self) -> Vec<(String, u64, String)> {
            let active = jobs(self.1.events_after(0), Some("p")).active;
            let shown = active.into_iter().map(|job| {
                assert_eq!(job.state, JobState::Waiting);
                (job.id, job.since_ms, job.waits.unwrap_or_default())
            });
            shown.collect()
        }
    }

    impl Drop for TestCore {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn reason(step: &str) -> String {
        format!("no device had a place for the run: the run limiter was busy, step {step}")
    }

    #[test]
    fn a_skeleton_wait_and_a_unit_gate_wait_are_listed_once_since_their_first_busy_answer() -> R {
        let mut core = TestCore::new("listed")?;
        let skeleton = core.busy(None, "Skeleton")?;
        let unit = core.busy(Some("U-1"), "test")?;
        core.busy(None, "Skeleton")?;
        core.busy(Some("U-1"), "lint")?;
        let expected = [
            ("slot/skeleton".to_owned(), skeleton, reason("Skeleton")),
            ("slot/U-1".to_owned(), unit, reason("lint")),
        ];
        assert_eq!(core.shown(), expected);
        assert!(jobs(core.1.events_after(0), Some("q")).active.is_empty());
        let names = jobs(core.1.events_after(0), None)
            .active
            .into_iter()
            .map(|job| job.unit);
        assert_eq!(
            names.collect::<Vec<_>>(),
            [Some("Skeleton step".to_owned()), Some("U-1".to_owned())]
        );
        Ok(())
    }

    #[test]
    fn a_unit_with_a_job_gets_the_wait_on_that_job() -> R {
        let mut core = TestCore::new("on-job")?;
        let queued = json!({"status": "in_merge_queue"});
        core.put("", "status", Some("U-2"), queued)?;
        let run = json!({"seq": 0, "kind": "run_queued", "project": "p", "unit": "U-1", "run": "7",
            "who": {"role": "program"}});
        core.1.record(serde_json::from_value(run)?)?;
        let first = core.busy(Some("U-1"), "test")?;
        let second = core.busy(Some("U-2"), "test")?;
        let all = jobs(core.1.events_after(0), None);
        let shown: Vec<_> = all
            .active
            .iter()
            .map(|job| (job.id.as_str(), job.since_ms, job.waits.clone()))
            .collect();
        assert_eq!(
            shown,
            [
                ("merge/U-2", second, Some(reason("test"))),
                ("7", first, Some(reason("test")))
            ]
        );
        Ok(())
    }

    #[test]
    fn each_way_of_ending_a_wait_removes_it() -> R {
        let output = |exit: i32| json!({"step": "test", "exit": exit, "output": "boom"});
        let tests = json!({"tests": [{"name": "test", "exit": 0}]});
        let ends: [(&str, &str, Option<&str>, Value); 9] = [
            ("p", "gate_step_output", Some("U-1"), output(1)),
            ("p", "gate_tests_finished", Some("U-1"), tests),
            ("p", "gate_result", Some("U-1"), json!({"outcome": "red"})),
            ("p", "run_finished", Some("U-1"), json!({})),
            ("p", "unit_gate_ran", Some("U-1"), json!({})),
            ("", "merged", Some("U-1"), json!({})),
            ("p", "status", Some("U-1"), json!({"status": "dropped"})),
            ("p", "status", Some("U-1"), json!({"status": "done"})),
            ("", "core_started", None, json!({})),
        ];
        for (index, (project, kind, unit, data)) in ends.into_iter().enumerate() {
            let mut core = TestCore::new(&format!("end-{index}"))?;
            core.busy(Some("U-1"), "test")?;
            assert_eq!(core.shown().len(), 1);
            core.put(project, kind, unit, data)?;
            assert!(core.shown().is_empty(), "{kind}");
        }
        let skeleton: [(&str, Value); 2] = [
            ("gate_step_output", json!({"step": "Skeleton", "output": "boom"})),
            ("project_step_done", json!({"step": "skeleton"})),
        ];
        for (kind, data) in skeleton {
            let mut core = TestCore::new(&format!("end-{kind}"))?;
            core.busy(None, "Skeleton")?;
            core.put("p", kind, None, data)?;
            assert!(core.shown().is_empty(), "{kind}");
        }
        Ok(())
    }
}
