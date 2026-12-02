//! Waiting runs pinned to a withdrawn device are released again after a run ends (R-137, R-099).

use crate::device::device_event;
use kapel_core::core::{Core, CoreError};
use kapel_device::silent::retired_ids;
use kapel_device::{DeviceId, Pool};
use kapel_model::RunOutcome;
use kapel_runs::list::RunList;
use kapel_runs::outcome::{Finished, RunError};
use kapel_runs::run::RunId;
use serde_json::json;

/// Why a listed run was not finished, or the pins were not released after it.
#[derive(Debug, thiserror::Error)]
pub enum FinishRunError {
    #[error("the run list cannot finish the run: {0:?}")]
    List(RunError),
    #[error("{0}")]
    Core(#[from] CoreError),
}

/// R-137, R-099: releases every waiting run pinned to a withdrawn device and returns their ids.
/// Journal first: the list changes only after every event is written, so on an error it stays as before.
/// The journal is append-only, so events written before the failing one stay.
pub fn unpin_withdrawn(core: &mut Core, pool: &Pool, list: &mut RunList) -> Result<Vec<RunId>, CoreError> {
    // Every id of the pool is a valid device id, so none is dropped here.
    let retired = retired_ids(pool);
    let devices: Vec<DeviceId> = retired.iter().filter_map(|id| DeviceId::new(*id).ok()).collect();
    for id in &devices {
        for run in list.pinned_to(id.as_str()) {
            core.record(device_event("run_unpinned", id, json!({"run": run.0})))?;
        }
    }
    Ok(devices.iter().flat_map(|id| list.release_device(id.as_str())).collect())
}

/// R-137, R-099: ends a started run, then releases the pins to withdrawn devices, so a run that returns to
/// waiting does not wait for such a device. A list error writes nothing.
/// The events of the run's end (`run_finished`, `run_returned`) are the caller's to write.
pub fn finish_listed_run(
    core: &mut Core,
    pool: &Pool,
    list: &mut RunList,
    id: RunId,
    outcome: RunOutcome,
) -> Result<(Finished, Vec<RunId>), FinishRunError> {
    let finished = list.finish(id, outcome).map_err(FinishRunError::List)?;
    let released = unpin_withdrawn(core, pool, list)?;
    Ok((finished, released))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_device::{Verdict, parse_devices};
    use kapel_runs::list::Run;
    use kapel_runs::run::{ProjectId, Requirements, RunKind};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A fresh journal, a pool with withdrawn `a` and in-pool `b`, and run 1 going on `a`, pinned to `pin`.
    fn setup(name: &str, pin: &str) -> Result<(TestDir, Core, Pool, RunList), Box<dyn std::error::Error>> {
        let dir = TestDir::new("withdrawnruns", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        let mut pool = Pool::new();
        for id in ["a", "b"] {
            let text = format!(
                "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1.0\"\nmemory_mib = 1024\n\
                 env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
                 [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\n"
            );
            let card = parse_devices(&text).map_err(|e| e.to_string())?.remove(0);
            let device = card.id.clone();
            pool.add(card, 10).map_err(|e| format!("{e:?}"))?;
            pool.apply_check(&device, Verdict::Confirmed)
                .map_err(|e| format!("{e:?}"))?;
        }
        let a = DeviceId::new("a").map_err(|e| e.to_string())?;
        pool.retire(&a).map_err(|e| format!("{e:?}"))?;
        let mut list = RunList::default();
        list.enqueue(Run {
            id: RunId(1),
            project: ProjectId("p".to_owned()),
            kind: RunKind::Short,
            requirements: Requirements {
                device: Some(pin.to_owned()),
                ..Requirements::default()
            },
            enqueued_at: 1,
        });
        list.start(RunId(1), "a").map_err(|e| format!("{e:?}"))?;
        Ok((dir, core, pool, list))
    }

    #[test]
    fn no_result_releases_the_run_once() -> R {
        let (_dir, mut core, pool, mut list) = setup("released", "a")?;
        let done = finish_listed_run(&mut core, &pool, &mut list, RunId(1), RunOutcome::NoResult)?;
        assert_eq!(done, (Finished::Requeued, vec![RunId(1)]));
        assert_eq!(list.runs()[0].requirements.device, None);
        let events = core.events_after(1).iter().map(|r| r.event());
        let seen: Vec<_> = events
            .map(|e| (e.kind.as_str(), e.device.as_deref(), e.data.clone()))
            .collect();
        assert_eq!(seen, [("run_unpinned", Some("a"), Some(json!({"run": 1})))]);
        assert!(unpin_withdrawn(&mut core, &pool, &mut list)?.is_empty());
        assert_eq!(core.events_after(1).len(), 1);
        Ok(())
    }

    #[test]
    fn a_green_run_and_a_pin_to_an_in_pool_device_release_nothing() -> R {
        let green = Finished::Done {
            counts_as_attempt: true,
        };
        for (name, pin, outcome, finished, waiting) in [
            ("green", "a", RunOutcome::Green, green, vec![]),
            ("in-pool", "b", RunOutcome::NoResult, Finished::Requeued, vec![RunId(1)]),
        ] {
            let (_dir, mut core, pool, mut list) = setup(name, pin)?;
            let done = finish_listed_run(&mut core, &pool, &mut list, RunId(1), outcome)?;
            assert_eq!(done, (finished, vec![]));
            assert_eq!(list.pinned_to(pin), waiting);
            assert!(core.events_after(1).is_empty());
        }
        Ok(())
    }

    #[test]
    fn an_unknown_run_is_an_error_and_writes_nothing() -> R {
        let (_dir, mut core, pool, mut list) = setup("unknown", "a")?;
        let result = finish_listed_run(&mut core, &pool, &mut list, RunId(9), RunOutcome::NoResult);
        assert!(matches!(result, Err(FinishRunError::List(RunError::Unknown(RunId(9))))));
        assert!(core.events_after(1).is_empty());
        assert_eq!(list.running_on("a"), [RunId(1)]);
        Ok(())
    }
}
