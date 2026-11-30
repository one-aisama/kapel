//! Wiring of run records to the journal.

use crate::device::{device_event, sweep_and_record};
use kapel_core::core::{Core, CoreError};
use kapel_device::vanish::Vanished;
use kapel_device::{DeviceId, Pool};
use kapel_runs::list::RunList;
use kapel_runs::outcome::DEVICE_LOST;
use kapel_runs::run::RunId;
use serde_json::json;

/// R-063, R-064, R-099: returns the runs of every lost device to waiting and records one `run_returned` event for each.
pub fn return_lost_runs(core: &mut Core, list: &mut RunList, lost: &[Vanished]) -> Result<Vec<RunId>, CoreError> {
    let mut returned = Vec::new();
    for v in lost {
        let Ok(id) = DeviceId::new(&v.id) else {
            continue;
        };
        for run in list.device_lost(&v.id) {
            let data = json!({"run": run.0, "cause": DEVICE_LOST});
            core.record(device_event("run_returned", &id, data))?;
            returned.push(run);
        }
    }
    Ok(returned)
}

/// R-063, R-064, R-099: sweeps the pool for silent devices, then returns their runs to waiting; gives both results.
pub fn sweep_and_return(
    core: &mut Core,
    pool: &mut Pool,
    list: &mut RunList,
    now: u64,
    threshold_secs: u64,
) -> Result<(Vec<Vanished>, Vec<RunId>), CoreError> {
    let vanished = sweep_and_record(core, pool, now, threshold_secs)?;
    let returned = return_lost_runs(core, list, &vanished)?;
    Ok((vanished, returned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_device::{Verdict, parse_devices};
    use kapel_runs::list::Run;
    use kapel_runs::run::{ProjectId, Requirements, RunKind};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn lost(name: &str) -> Vanished {
        Vanished {
            id: name.to_owned(),
            silent_for_secs: 90,
            reason: "silent".to_owned(),
        }
    }

    /// Runs 1 and 2 on device `a`, run 3 on device `b`, over a fresh journal.
    fn setup(name: &str) -> Result<(Core, RunList, std::path::PathBuf), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-run-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        let mut list = RunList::default();
        for (id, device) in [(1, "a"), (2, "a"), (3, "b")] {
            list.enqueue(Run {
                id: RunId(id),
                project: ProjectId("p".to_owned()),
                kind: RunKind::Short,
                requirements: Requirements::default(),
                enqueued_at: id,
            });
            list.start(RunId(id), device).map_err(|e| format!("{e:?}"))?;
        }
        Ok((core, list, dir))
    }

    #[test]
    fn losing_a_device_records_its_runs_and_leaves_the_other_running() -> R {
        let (mut core, mut list, dir) = setup("lose")?;
        let before = core.events_after(0).len() as u64;
        let returned = return_lost_runs(&mut core, &mut list, &[lost("a")])?;
        assert_eq!(returned, [RunId(1), RunId(2)]);
        let events = core.events_after(before);
        assert_eq!(events.len(), 2);
        for (rec, run) in events.iter().zip([1, 2]) {
            let e = rec.event();
            assert_eq!((e.kind.as_str(), e.device.as_deref()), ("run_returned", Some("a")));
            assert_eq!(e.data, Some(json!({"run": run, "cause": "device_lost"})));
        }
        let mut waiting: Vec<_> = list.runs().iter().map(|r| r.id).collect();
        waiting.sort();
        assert_eq!(waiting, [RunId(1), RunId(2)]);
        assert_eq!(list.excluded_devices(RunId(1)), ["a".to_owned()]);
        assert!(list.excluded_devices(RunId(3)).is_empty());
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn an_empty_lost_list_records_nothing() -> R {
        let (mut core, mut list, dir) = setup("empty")?;
        let before = core.events_after(0).len() as u64;
        assert!(return_lost_runs(&mut core, &mut list, &[])?.is_empty());
        assert!(core.events_after(before).is_empty());
        assert!(list.runs().is_empty());
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    /// A pool with devices `a` (last seen at 10) and `b` (last seen at 1000), both in the pool.
    fn pool_ab() -> Result<Pool, Box<dyn std::error::Error>> {
        let card = |id: &str| {
            format!(
                "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1.0\"\nmemory_mib = 1024\n\
                 env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
                 [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\ngit = \"2.50\"\n"
            )
        };
        let cards = parse_devices(&format!("{}{}", card("a"), card("b"))).map_err(|e| e.to_string())?;
        let mut pool = Pool::new();
        for (card, seen) in cards.iter().zip([10, 1000]) {
            pool.add(card.clone(), seen).map_err(|e| format!("{e:?}"))?;
            pool.apply_check(&card.id, Verdict::Confirmed)
                .map_err(|e| format!("{e:?}"))?;
        }
        Ok(pool)
    }

    fn kinds(core: &Core) -> Vec<String> {
        core.events_after(0)
            .iter()
            .map(|r| r.event().kind.clone())
            .filter(|k| k != "core_started")
            .collect()
    }

    #[test]
    fn a_silent_device_vanishes_and_its_runs_return() -> R {
        let (mut core, mut list, dir) = setup("sweep")?;
        let mut pool = pool_ab()?;
        let (gone, returned) = sweep_and_return(&mut core, &mut pool, &mut list, 1010, 100)?;
        assert_eq!(gone.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["a"]);
        assert_eq!(returned, [RunId(1), RunId(2)]);
        assert_eq!(kinds(&core), ["device_vanished", "run_returned", "run_returned"]);
        assert_eq!(list.runs().len(), 2);
        assert!(list.excluded_devices(RunId(3)).is_empty());
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_second_sweep_records_nothing() -> R {
        let (mut core, mut list, dir) = setup("again")?;
        let mut pool = pool_ab()?;
        sweep_and_return(&mut core, &mut pool, &mut list, 1010, 100)?;
        let (gone, returned) = sweep_and_return(&mut core, &mut pool, &mut list, 1020, 100)?;
        assert!((gone.is_empty(), returned.is_empty()) == (true, true));
        assert_eq!(kinds(&core).len(), 3);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn nothing_silent_records_nothing() -> R {
        let (mut core, mut list, dir) = setup("quiet")?;
        let mut pool = pool_ab()?;
        let (gone, returned) = sweep_and_return(&mut core, &mut pool, &mut list, 1010, 10_000)?;
        assert!(gone.is_empty() && returned.is_empty());
        assert!(kinds(&core).is_empty());
        assert!(list.runs().is_empty());
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
