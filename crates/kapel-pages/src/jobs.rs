//! Jobs of the Jobs tab and the Processes page: the active runs (R-120, R-127).

use kapel_journal::{Event, KAPEL_WIDE, Recorded};
use kapel_link::{Job, JobKind, JobState, Jobs};

/// The active jobs in start order; `None` takes all projects. The journal stays empty here.
pub fn jobs(events: &[Recorded], project: Option<&str>) -> Jobs {
    let mut active: Vec<Job> = Vec::new();
    for rec in events {
        let event = rec.event();
        match event.kind.as_str() {
            "run_queued" => {
                if let (Some(id), Some(unit)) = (&event.run, &event.unit) {
                    active.push(Job {
                        project: event.project.clone(),
                        id: id.clone(),
                        unit: Some(unit.clone()),
                        kind: JobKind::Run,
                        state: JobState::Waiting,
                        device: None,
                        since_ms: rec.at_ms(),
                    });
                }
            }
            "run_started" | "run_returned" | "run_cancelled" => {
                let Some(at) = run_job(&active, event) else { continue };
                match event.kind.as_str() {
                    "run_cancelled" => drop(active.remove(at)),
                    "run_started" => {
                        active[at].state = JobState::Running;
                        active[at].device.clone_from(&event.device);
                    }
                    _ => {
                        active[at].state = JobState::Waiting;
                        active[at].device = None;
                    }
                }
            }
            _ => {}
        }
    }
    active.retain(|job| project.is_none_or(|name| name == job.project));
    Jobs {
        active,
        journal: Vec::new(),
    }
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
}
