//! Jobs of the Jobs tab and the Processes page: the active runs (R-120, R-127).

use crate::slotjobs;
use kapel_journal::{Event, KAPEL_WIDE, Recorded};
use kapel_link::{FinishedJob, Job, JobKind, JobOutcome, JobState, Jobs};
use kapel_model::{RunOutcome, UnitStatus};
use std::collections::{HashMap, HashSet};

/// The active jobs in start order and the finished runs newest first; `None` takes all projects.
pub fn jobs(events: &[Recorded], project: Option<&str>) -> Jobs {
    let mut active: Vec<Job> = Vec::new();
    let mut journal: Vec<FinishedJob> = Vec::new();
    let mut run_projects: HashMap<&str, &str> = HashMap::new();
    let mut merge_gates: HashSet<(&str, &str)> = HashSet::new();
    for rec in events {
        let event = rec.event();
        match event.kind.as_str() {
            "run_queued" => {
                let data = |key| event.data.as_ref()?.get(key)?.as_str();
                // A gate run names its unit in the data only.
                let unit = event.unit.as_deref().or_else(|| data("unit"));
                if let (Some(id), Some(unit)) = (&event.run, unit.filter(|unit| !unit.is_empty())) {
                    run_projects.insert(unit, &event.project);
                    if event.data.as_ref().is_some_and(|data| data["merge_gate"] == true) {
                        merge_gates.insert((&event.project, id));
                    }
                    active.push(Job {
                        project: event.project.clone(),
                        id: id.clone(),
                        unit: Some(unit.to_owned()),
                        kind: JobKind::Run,
                        state: JobState::Waiting,
                        device: None,
                        since_ms: rec.at_ms(),
                        waits: None,
                        session: data("session").map(str::to_owned),
                        under: None,
                    });
                }
            }
            "run_waits" => {
                let Some(at) = run_job(&active, event) else { continue };
                if active[at].state == JobState::Waiting {
                    let reason = event.data.as_ref().and_then(|data| data.get("reason"));
                    active[at].waits = reason.and_then(|reason| reason.as_str()).map(str::to_owned);
                }
            }
            "run_finished" => {
                let Some(at) = run_job(&active, event) else { continue };
                let job = active.remove(at);
                let outcome = match event.outcome {
                    Some(RunOutcome::Green) => JobOutcome::Done,
                    Some(RunOutcome::Red) => JobOutcome::Failed,
                    Some(RunOutcome::NoResult) | None => JobOutcome::NoResult,
                };
                journal.push(FinishedJob {
                    project: job.project,
                    id: job.id,
                    unit: job.unit,
                    kind: JobKind::Run,
                    outcome,
                    at_ms: rec.at_ms(),
                });
            }
            "run_started" | "run_returned" | "run_cancelled" => {
                let Some(at) = run_job(&active, event) else { continue };
                match event.kind.as_str() {
                    "run_cancelled" => drop(active.remove(at)),
                    "run_started" => {
                        active[at].state = JobState::Running;
                        active[at].device.clone_from(&event.device);
                        active[at].waits = None;
                    }
                    _ => {
                        active[at].state = JobState::Waiting;
                        active[at].device = None;
                    }
                }
            }
            "status" | "merged" | "merge_failed" | "queue_left" => {
                let Some(unit) = event.unit.as_deref() else { continue };
                let id = format!("merge/{unit}");
                let project = run_projects.get(unit).map_or(event.project.as_str(), |name| *name);
                let open = active.iter().position(|job| job.id == id);
                let queued = event.data.as_ref().and_then(|data| data.get("status"))
                    == Some(&serde_json::json!(UnitStatus::InMergeQueue));
                if event.kind == "status" && queued {
                    if open.is_none() {
                        active.push(Job {
                            project: project.to_owned(),
                            id,
                            unit: Some(unit.to_owned()),
                            kind: JobKind::Merge,
                            state: JobState::Waiting,
                            device: None,
                            since_ms: rec.at_ms(),
                            waits: None,
                            session: None,
                            under: None,
                        });
                    }
                } else if let Some(at) = open {
                    let job = active.remove(at);
                    let outcome = match event.kind.as_str() {
                        "merged" => Some(JobOutcome::Done),
                        "merge_failed" => Some(JobOutcome::Failed),
                        _ => None,
                    };
                    journal.extend(outcome.map(|outcome| FinishedJob {
                        project: job.project,
                        id: job.id,
                        unit: job.unit,
                        kind: JobKind::Merge,
                        outcome,
                        at_ms: rec.at_ms(),
                    }));
                }
            }
            _ => {}
        }
    }
    slotjobs::add(&mut active, events);
    active.retain(|job| project.is_none_or(|name| name == job.project));
    journal.retain(|job| project.is_none_or(|name| name == job.project));
    journal.reverse();
    nest(&mut active, &merge_gates);
    Jobs { active, journal }
}

/// Puts each merge gate run right after the open merge row of its unit, which takes the run's state.
fn nest(active: &mut Vec<Job>, merge_gates: &HashSet<(&str, &str)>) {
    let own = |gate: &Job, row: &Job| {
        row.kind == JobKind::Merge
            && row.unit == gate.unit
            && (row.project == gate.project || row.project == KAPEL_WIDE)
    };
    let merges: Vec<Job> = active
        .iter()
        .filter(|job| job.kind == JobKind::Merge)
        .cloned()
        .collect();
    let nested = |job: &Job| {
        job.kind == JobKind::Run
            && merge_gates.contains(&(&*job.project, &*job.id))
            && merges.iter().any(|row| own(job, row))
    };
    let (gates, mut rows): (Vec<Job>, Vec<Job>) = std::mem::take(active).into_iter().partition(nested);
    for mut gate in gates {
        let Some(at) = rows.iter().position(|row| own(&gate, row)) else {
            continue;
        };
        rows[at].state = gate.state.clone();
        gate.under = Some(rows[at].id.clone());
        rows.insert(at + 1, gate);
    }
    *active = rows;
}

/// The run named by the envelope, else by `data.run`. A Kapel-wide event is matched by the number alone.
fn run_job(active: &[Job], event: &Event) -> Option<usize> {
    let numbered = || Some(event.data.as_ref()?.get("run")?.as_u64()?.to_string());
    let id = event.run.clone().or_else(numbered)?;
    let any = event.project == KAPEL_WIDE;
    active
        .iter()
        .position(|job| job.id == id && (any || job.project == event.project))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use serde_json::{Value, json};
    use std::path::PathBuf;

    /// A temp folder that is removed on drop.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    /// Records an event of `project` about `unit`; `more` holds the other fields of the envelope.
    fn put(core: &mut Core, project: &str, kind: &str, unit: Option<&str>, more: Value) -> Result<(), String> {
        let mut value = more;
        value["seq"] = 0.into();
        value["kind"] = kind.into();
        value["project"] = project.into();
        value["unit"] = unit.into();
        value["who"] = json!({"role": "program"});
        let event = serde_json::from_value(value).map_err(|e| e.to_string())?;
        core.record(event).map(drop).map_err(|e| e.to_string())
    }

    #[test]
    fn queued_running_returned_and_cancelled_runs_and_the_project_filter() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-jobs-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        for (project, run, unit) in [("p", "1", "U-1"), ("q", "2", "U-2"), ("p", "3", "U-3")] {
            put(&mut core, project, "run_queued", Some(unit), json!({"run": run}))?;
        }
        for (project, run) in [("q", "2"), ("p", "3")] {
            let more = json!({"run": run, "device": "d"});
            put(&mut core, project, "run_started", None, more)?;
        }
        put(&mut core, "p", "run_cancelled", None, json!({"run": "3"}))?;

        let all = jobs(core.events_after(0), None);
        let active: Vec<_> = all
            .active
            .iter()
            .map(|j| (j.id.as_str(), &j.state, j.device.as_deref()))
            .collect();
        let running = ("2", &JobState::Running, Some("d"));
        assert_eq!(active, [("1", &JobState::Waiting, None), running]);
        assert!(all.journal.is_empty());

        let own = jobs(core.events_after(0), Some("q"));
        assert_eq!(own.active, all.active[1..]);
        // The return of a lost device's run is Kapel-wide.
        put(&mut core, "", "run_returned", None, json!({"data": {"run": 2}}))?;
        let returned = jobs(core.events_after(0), Some("q"));
        assert_eq!(returned.active[0].state, JobState::Waiting);
        assert_eq!(returned.active[0].device, None);
        Ok(())
    }

    #[test]
    fn a_queued_run_names_the_session_that_started_it() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-jobs-session-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let named = json!({"run": "1", "data": {"unit": "U-1", "session": "2"}});
        put(&mut core, "p", "run_queued", None, named)?;
        put(&mut core, "p", "run_queued", Some("U-2"), json!({"run": "2"}))?;
        let all = jobs(core.events_after(0), None);
        let shown: Vec<_> = all
            .active
            .iter()
            .map(|j| (j.unit.as_deref(), j.session.as_deref()))
            .collect();
        assert_eq!(shown, [(Some("U-1"), Some("2")), (Some("U-2"), None)]);
        Ok(())
    }

    #[test]
    fn a_queued_run_shows_why_it_waits_until_it_starts() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-jobs-waits-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        put(&mut core, "p", "run_queued", Some("U-1"), json!({"run": "1"}))?;
        let busy = json!({"run": "1", "data": {"reason": "busy"}});
        put(&mut core, "p", "run_waits", Some("U-1"), busy.clone())?;
        let waiting = jobs(core.events_after(0), None);
        assert_eq!(waiting.active[0].waits.as_deref(), Some("busy"));

        put(&mut core, "p", "run_started", None, json!({"run": "1", "device": "d"}))?;
        assert_eq!(jobs(core.events_after(0), None).active[0].waits, None);
        // A wait journaled for a running run is not a reason the job waits.
        put(&mut core, "p", "run_waits", Some("U-1"), busy)?;
        assert_eq!(jobs(core.events_after(0), None).active[0].waits, None);
        Ok(())
    }

    #[test]
    fn finished_runs_enter_the_journal_newest_first_by_outcome_and_project() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-jobs-done-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let runs = [("p", "1", "green"), ("q", "2", "red"), ("p", "3", "no_result")];
        for (project, run, _) in runs {
            put(&mut core, project, "run_queued", Some("U-1"), json!({"run": run}))?;
        }
        put(&mut core, "p", "run_queued", Some("U-9"), json!({"run": "4"}))?;
        for (project, run, outcome) in runs {
            put(
                &mut core,
                project,
                "run_finished",
                Some("U-1"),
                json!({"run": run, "outcome": outcome}),
            )?;
        }
        let all = jobs(core.events_after(0), None);
        let order: Vec<_> = all.journal.iter().map(|j| (j.id.as_str(), &j.outcome)).collect();
        assert_eq!(
            order,
            [
                ("3", &JobOutcome::NoResult),
                ("2", &JobOutcome::Failed),
                ("1", &JobOutcome::Done)
            ]
        );
        assert!(all.journal.iter().all(|j| j.kind == JobKind::Run && j.at_ms > 0));
        assert_eq!(all.active.len(), 1);
        let own = jobs(core.events_after(0), Some("p"));
        assert_eq!(own.journal, [all.journal[0].clone(), all.journal[2].clone()]);
        Ok(())
    }

    #[test]
    fn a_merge_opens_on_the_queue_and_closes_as_done_failed_or_gone() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-jobs-merge-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let queued = json!({"data": {"status": "in_merge_queue"}});
        put(&mut core, "p", "run_queued", Some("U-1"), json!({"run": "1"}))?;
        for unit in ["U-1", "U-2", "U-3", "U-4"] {
            put(&mut core, "", "status", Some(unit), queued.clone())?;
        }
        let open = jobs(core.events_after(0), None);
        let ids: Vec<_> = open
            .active
            .iter()
            .map(|j| (j.id.as_str(), j.project.as_str()))
            .collect();
        assert_eq!(
            ids[1..],
            [
                ("merge/U-1", "p"),
                ("merge/U-2", ""),
                ("merge/U-3", ""),
                ("merge/U-4", "")
            ]
        );
        put(&mut core, "", "merged", Some("U-1"), json!({}))?;
        put(&mut core, "", "merge_failed", Some("U-2"), json!({}))?;
        put(&mut core, "", "queue_left", Some("U-3"), json!({}))?;
        let other = json!({"data": {"status": "running"}});
        put(&mut core, "", "status", Some("U-4"), other)?;
        let all = jobs(core.events_after(0), None);
        assert_eq!(all.active.len(), 1);
        let done: Vec<_> = all.journal.iter().map(|j| (j.id.as_str(), &j.outcome)).collect();
        assert_eq!(
            done,
            [("merge/U-2", &JobOutcome::Failed), ("merge/U-1", &JobOutcome::Done)]
        );
        assert!(all.journal.iter().all(|j| j.kind == JobKind::Merge));
        Ok(())
    }

    #[test]
    fn a_merge_gate_run_is_listed_under_its_merge_row_which_takes_its_state() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-jobs-under-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let queued = json!({"data": {"status": "in_merge_queue"}});
        put(&mut core, "p", "status", Some("U-1"), queued.clone())?;
        put(&mut core, "p", "status", Some("U-2"), queued)?;
        let gate = json!({"run": "1", "data": {"unit": "U-1", "merge_gate": true}});
        put(&mut core, "p", "run_queued", None, gate)?;
        // A unit gate run and a merge gate run without a merge row stay where they started.
        put(&mut core, "p", "run_queued", Some("U-2"), json!({"run": "2"}))?;
        let alone = json!({"run": "3", "data": {"unit": "U-3", "merge_gate": true}});
        put(&mut core, "p", "run_queued", None, alone)?;
        put(&mut core, "p", "run_started", None, json!({"run": "1", "device": "d"}))?;
        let all = jobs(core.events_after(0), None);
        let shown: Vec<_> = all
            .active
            .iter()
            .map(|j| (j.id.as_str(), &j.state, j.under.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [
                ("merge/U-1", &JobState::Running, None),
                ("1", &JobState::Running, Some("merge/U-1")),
                ("merge/U-2", &JobState::Waiting, None),
                ("2", &JobState::Waiting, None),
                ("3", &JobState::Waiting, None),
            ]
        );
        put(
            &mut core,
            "p",
            "run_finished",
            None,
            json!({"run": "1", "outcome": "green"}),
        )?;
        assert_eq!(jobs(core.events_after(0), None).active[0].state, JobState::Waiting);
        Ok(())
    }
}
