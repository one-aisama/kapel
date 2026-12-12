//! The run list mirrored from the run events of the journal (R-065, R-064, R-137).

use crate::runneeds::kind_of;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_metrics::kind;
use kapel_runs::list::{Run, RunList};
use kapel_runs::run::{ProjectId, Requirements, RunId, RunKind};
use kapel_wire::unpinreplay::replay_unpinned;
use kapel_wire::withdrawnruns::{FinishRunError, finish_listed_run};

/// The run list of one project, or of all projects, as the run events of the journal tell it, and the last event seen.
pub struct RunMirror {
    pub list: RunList,
    /// `None`: the runs of all projects.
    project: Option<String>,
    seen: u64,
}

impl RunMirror {
    /// Replays the run events of `project` in journal order, then the unpins.
    pub fn from_events(events: &[Recorded], project: &str) -> Self {
        Self::replay(events, Some(project.to_owned()))
    }

    /// R-060, R-065: the one list of the runs of all projects, replayed the same way.
    pub fn of_all_projects(events: &[Recorded]) -> Self {
        Self::replay(events, None)
    }

    fn replay(events: &[Recorded], project: Option<String>) -> Self {
        let mut mirror = Self {
            list: RunList::default(),
            project,
            seen: 0,
        };
        for rec in events {
            let _no_journal_write = mirror.apply(rec, None);
        }
        replay_unpinned(&mut mirror.list, events);
        mirror
    }

    /// Handles the events after the last seen one; a finished run also releases the pins to withdrawn devices.
    /// A run the list does not know is skipped.
    pub fn follow(&mut self, core: &mut Core, pool: &kapel_device::Pool) -> Result<(), CoreError> {
        let fresh = core.events_after(self.seen).to_vec();
        for rec in &fresh {
            self.apply(rec, Some((&mut *core, pool)))?;
        }
        self.seen = core.events_after(0).last().map_or(self.seen, |r| r.event().seq);
        Ok(())
    }

    fn apply(&mut self, rec: &Recorded, release: Option<(&mut Core, &kapel_device::Pool)>) -> Result<(), CoreError> {
        let e = rec.event();
        self.seen = e.seq;
        let device = e.device.as_deref().unwrap_or_default();
        match e.kind.as_str() {
            // The event is Kapel-wide and its device is the lost one; the live sweep may have moved the run already.
            kind::RUN_RETURNED => {
                let run = e.data.as_ref().and_then(|data| data.get("run")?.as_u64());
                if run.is_some_and(|run| self.list.running_on(device).contains(&RunId(run))) {
                    self.list.device_lost(device);
                }
                return Ok(());
            }
            // R-134: the run is named in the data only; the envelope has none.
            "run_cancelled" => {
                let run = e.data.as_ref().and_then(|data| data.get("run")?.as_u64());
                if let Some(run) = run
                    && self.project.as_ref().is_none_or(|own| *own == e.project)
                {
                    self.list.cancel(RunId(run));
                }
                return Ok(());
            }
            "device_confirmed" => {
                self.list.device_back(device);
                return Ok(());
            }
            _ => {}
        }
        let Some(id) = e.run.as_deref().and_then(|run| run.parse().ok()).map(RunId) else {
            return Ok(());
        };
        if self.project.as_ref().is_some_and(|own| *own != e.project) {
            return Ok(());
        }
        match (e.kind.as_str(), e.outcome, release) {
            (kind::RUN_QUEUED, ..) => {
                let data = e.data.as_ref();
                let named = data.and_then(|data| kind_of(data.get("kind")?.as_str()?));
                let needs = data.and_then(|data| data.get("needs"));
                let needs = needs.map_or_else(
                    || Ok(Requirements::default()),
                    |needs| Requirements::from_json(&needs.to_string()),
                );
                // Requirements that cannot be read are not guessed at: the run is not listed (R-069).
                if let Ok(requirements) = needs {
                    self.list.enqueue(Run {
                        id,
                        project: ProjectId(e.project.clone()),
                        kind: named.unwrap_or(RunKind::Long),
                        requirements,
                        enqueued_at: rec.at_ms() / 1000,
                    });
                }
            }
            (kind::RUN_STARTED, ..) => {
                let _unknown_or_started = self.list.start(id, device);
            }
            (kind::RUN_FINISHED, Some(outcome), None) => {
                // A run that is not going is closed while it waits; an unknown one changes nothing.
                if self.list.finish(id, outcome).is_err() {
                    self.list.cancel(id);
                }
            }
            (kind::RUN_FINISHED, Some(outcome), Some((core, pool))) => {
                match finish_listed_run(core, pool, &mut self.list, id, outcome) {
                    Err(FinishRunError::Core(error)) => return Err(error),
                    Err(FinishRunError::List(_)) => {
                        self.list.cancel(id);
                    }
                    Ok(_) => {}
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devbeat::LocalAlive;
    use crate::devdesk::DeviceDesk;
    use kapel_device::DeviceId;
    use kapel_metrics::settings::Settings;
    use kapel_model::RunOutcome;
    use kapel_model::testdir::TestDir;
    use kapel_runs::run::Os;
    use kapel_wire::device::device_event;
    use kapel_wire::runevents::{record_run_finished, record_run_queued, record_run_queued_with, record_run_started};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn journal(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new(&format!("runmirror-{name}"))?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn a_started_run_goes_on_its_device_and_a_finished_one_leaves() -> R {
        let (_dir, mut core) = journal("life")?;
        let mut mirror = RunMirror::from_events(core.events_after(0), "p");
        let pool = kapel_device::Pool::new();
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_queued(&mut core, "other", RunId(2), "U-2")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "a")?;
        mirror.follow(&mut core, &pool)?;
        assert_eq!(
            (mirror.list.running_on("a"), mirror.list.runs().len()),
            (vec![RunId(1)], 0)
        );
        record_run_finished(&mut core, "p", RunId(1), "U-1", Some("a"), RunOutcome::Green)?;
        record_run_finished(&mut core, "p", RunId(5), "U-5", None, RunOutcome::Red)?;
        mirror.follow(&mut core, &pool)?;
        assert!(mirror.list.running_on("a").is_empty() && mirror.list.runs().is_empty());
        Ok(())
    }

    #[test]
    fn the_mirror_of_all_projects_holds_the_runs_of_both() -> R {
        let (_dir, mut core) = journal("all")?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_queued(&mut core, "q", RunId(2), "U-2")?;
        record_run_queued(&mut core, "q", RunId(3), "U-3")?;
        record_run_started(&mut core, "q", RunId(3), "U-3", "a")?;
        let all = RunMirror::of_all_projects(core.events_after(0));
        let waiting: Vec<_> = all.list.runs().iter().map(|r| r.id).collect();
        assert_eq!(
            (waiting, all.list.running_on("a")),
            (vec![RunId(1), RunId(2)], vec![RunId(3)])
        );
        Ok(())
    }

    #[test]
    fn a_restart_gives_the_same_list_and_an_unpin_event_is_replayed() -> R {
        let (_dir, mut core) = journal("restart")?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        record_run_started(&mut core, "p", RunId(2), "U-2", "a")?;
        let mut event = crate::recover::program_event("p", "run_unpinned", None);
        event.data = Some(serde_json::json!({"run": 1}));
        core.record(event)?;
        let again = RunMirror::from_events(core.events_after(0), "p");
        assert_eq!(
            (again.list.runs().len(), again.list.running_on("a")),
            (1, vec![RunId(2)])
        );
        assert_eq!(
            again.list.runs(),
            RunMirror::from_events(core.events_after(0), "p").list.runs()
        );
        Ok(())
    }

    #[test]
    fn a_returned_run_waits_after_a_restart_until_it_is_finished_or_the_device_is_confirmed() -> R {
        let (_dir, mut core) = journal("returned")?;
        let pool = kapel_device::Pool::new();
        let a = DeviceId::new("a").map_err(|e| e.to_string())?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "a")?;
        core.record(device_event(kind::RUN_RETURNED, &a, serde_json::json!({"run": 1})))?;
        let mut live = RunMirror::from_events(core.events_after(0), "p");
        assert_eq!((live.list.runs().len(), live.list.running_on("a")), (1, vec![]));
        assert_eq!(live.list.excluded_devices(RunId(1)), ["a".to_owned()]);
        core.record(device_event("device_confirmed", &a, serde_json::json!({})))?;
        live.follow(&mut core, &pool)?;
        assert!(live.list.excluded_devices(RunId(1)).is_empty());
        let again = RunMirror::from_events(core.events_after(0), "p");
        assert!(again.list.excluded_devices(RunId(1)).is_empty());
        record_run_finished(&mut core, "p", RunId(1), "U-1", None, RunOutcome::NoResult)?;
        live.follow(&mut core, &pool)?;
        assert!(live.list.runs().is_empty());
        let again = RunMirror::from_events(core.events_after(0), "p");
        assert!(again.list.runs().is_empty());
        Ok(())
    }

    #[test]
    fn queued_runs_keep_their_kind_and_requirements_also_after_a_rebuild() -> R {
        let (_dir, mut core) = journal("needs")?;
        let pool = kapel_device::Pool::new();
        let mut live = RunMirror::from_events(core.events_after(0), "p");
        let windows = Requirements {
            os: Some(Os::Windows),
            ..Requirements::default()
        };
        let heavy = Requirements {
            programs: vec!["cargo".to_owned()],
            min_memory_mb: 4000,
            device: Some("a".to_owned()),
            ..Requirements::default()
        };
        record_run_queued_with(&mut core, "p", RunId(1), "U-1", RunKind::HoldsOtherWork, &windows)?;
        record_run_queued_with(&mut core, "p", RunId(2), "U-2", RunKind::Long, &heavy)?;
        record_run_queued(&mut core, "p", RunId(3), "U-3")?;
        live.follow(&mut core, &pool)?;
        let again = RunMirror::from_events(core.events_after(0), "p");
        for mirror in [&live, &again] {
            let runs = mirror.list.runs().iter();
            let kept: Vec<_> = runs.map(|r| (r.id, r.kind, r.requirements.clone())).collect();
            let expected = [
                (RunId(1), RunKind::HoldsOtherWork, windows.clone()),
                (RunId(2), RunKind::Long, heavy.clone()),
                (RunId(3), RunKind::Long, Requirements::default()),
            ];
            assert_eq!(kept, expected);
        }
        Ok(())
    }

    fn cancel(core: &mut Core, project: &str, data: serde_json::Value) -> R {
        let mut event = crate::recover::program_event(project, "run_cancelled", None);
        event.data = Some(data);
        core.record(event)?;
        Ok(())
    }

    #[test]
    fn a_cancelled_waiting_run_leaves_the_list_also_after_a_replay() -> R {
        let (_dir, mut core) = journal("cancelled")?;
        let pool = kapel_device::Pool::new();
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_queued(&mut core, "p", RunId(2), "U-2")?;
        let mut live = RunMirror::from_events(core.events_after(0), "p");
        cancel(&mut core, "p", serde_json::json!({}))?;
        live.follow(&mut core, &pool)?;
        assert_eq!(live.list.runs().len(), 2);
        cancel(&mut core, "p", serde_json::json!({"run": 1}))?;
        live.follow(&mut core, &pool)?;
        let again = RunMirror::from_events(core.events_after(0), "p");
        for mirror in [&live, &again] {
            let waiting: Vec<_> = mirror.list.runs().iter().map(|r| r.id).collect();
            assert_eq!(waiting, [RunId(2)]);
        }
        Ok(())
    }

    #[test]
    fn a_cancel_of_another_project_does_not_touch_the_list_of_one_project() -> R {
        let (_dir, mut core) = journal("foreign-cancel")?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        cancel(&mut core, "other", serde_json::json!({"run": 1}))?;
        let own = RunMirror::from_events(core.events_after(0), "p");
        assert_eq!(own.list.runs().len(), 1);
        Ok(())
    }

    #[test]
    fn a_windows_run_on_a_linux_pool_asks_for_the_device_at_the_first_tick() -> R {
        let (_dir, mut core) = journal("windows")?;
        let id = DeviceId::new("local").map_err(|e| e.to_string())?;
        let data = serde_json::json!({
            "os": "linux", "os_version": "1", "memory_mib": 8000, "cores": 4, "cpu_model": "m",
            "programs": {"git": "2"}, "env_version": "1", "projects": ["p"], "kind": "own",
        });
        core.record(device_event("device_added", &id, data))?;
        core.record(device_event("device_confirmed", &id, serde_json::json!({})))?;
        let windows = Requirements {
            os: Some(Os::Windows),
            ..Requirements::default()
        };
        record_run_queued_with(&mut core, "p", RunId(1), "U-1", RunKind::Short, &windows)?;
        let mut desk = DeviceDesk::open(&mut core, "p", Box::new(LocalAlive))?;
        desk.tick(&mut core, &Settings::default(), 5)?;
        let items = desk.inbox.open_items();
        assert_eq!(items.len(), 1);
        assert!(items[0].title.contains("Windows"));
        Ok(())
    }
}
