//! Wiring of run records to the journal.

use crate::device::{device_event, record_vanished, sweep_or_restore};
use kapel_core::core::{Core, CoreError};
use kapel_device::vanish::Vanished;
use kapel_device::{DeviceId, Pool};
use kapel_runs::list::RunList;
use kapel_runs::outcome::DEVICE_LOST;
use kapel_runs::run::RunId;
use serde_json::json;

/// R-063, R-064, R-099: returns the runs of every lost device to waiting and records one `run_returned` event for each.
/// Journal first: the list changes only after every event is written, so on an error it stays as before.
/// The journal is append-only, so events written before the failing one stay.
pub fn return_lost_runs(core: &mut Core, list: &mut RunList, lost: &[Vanished]) -> Result<Vec<RunId>, CoreError> {
    let (returned, devices) = record_lost_runs(core, list, lost)?;
    for device in devices {
        list.device_lost(device);
    }
    Ok(returned)
}

/// Records the returns without changing the list; gives the run ids in event order and the devices to commit.
fn record_lost_runs<'a>(
    core: &mut Core,
    list: &RunList,
    lost: &'a [Vanished],
) -> Result<(Vec<RunId>, Vec<&'a str>), CoreError> {
    let mut returned = Vec::new();
    let mut devices = Vec::new();
    for v in lost {
        let Ok(id) = DeviceId::new(&v.id) else {
            continue;
        };
        if devices.contains(&v.id.as_str()) {
            continue;
        }
        devices.push(v.id.as_str());
        for run in list.running_on(&v.id) {
            let data = json!({"run": run.0, "cause": DEVICE_LOST});
            core.record(device_event("run_returned", &id, data))?;
            returned.push(run);
        }
    }
    Ok((returned, devices))
}

/// R-063, R-064, R-099: sweeps the pool for silent devices, then returns their runs to waiting; gives both results.
/// All `device_vanished` events are written first, then all `run_returned` events.
/// Journal first: when a write fails, the pool and the list stay as before.
/// The journal is append-only, so events written before the failing one stay.
pub fn sweep_and_return(
    core: &mut Core,
    pool: &mut Pool,
    list: &mut RunList,
    now: u64,
    threshold_secs: u64,
) -> Result<(Vec<Vanished>, Vec<RunId>), CoreError> {
    let (vanished, returned) = sweep_or_restore(pool, now, threshold_secs, |swept| {
        record_vanished(core, swept)?;
        let (returned, _) = record_lost_runs(core, list, swept)?;
        Ok(returned)
    })?;
    for v in &vanished {
        list.device_lost(&v.id);
    }
    Ok((vanished, returned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_device::{Verdict, parse_devices};
    use kapel_model::Role;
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
    fn setup(name: &str) -> Result<(TestDir, Core, RunList), Box<dyn std::error::Error>> {
        let dir = TestDir::new("run", name)?;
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
        Ok((dir, core, list))
    }

    #[test]
    fn losing_a_device_records_its_runs_and_leaves_the_other_running() -> R {
        let (_dir, mut core, mut list) = setup("lose")?;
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
        Ok(())
    }

    #[test]
    fn a_failed_write_leaves_the_list_as_before() -> R {
        for (name, n) in [("fail0", 0), ("fail1", 1), ("fail2", 2)] {
            let (_dir, mut core, mut list) = setup(name)?;
            let mut last = draft_in("kapel", "note", Role::Program, None, json!({}));
            last.seq = u64::MAX - n;
            core.append(last)?;
            let result = return_lost_runs(&mut core, &mut list, &[lost("a")]);
            if n == 2 {
                assert_eq!(result?, [RunId(1), RunId(2)]);
                continue;
            }
            assert!(result.is_err());
            assert_eq!(list.running_on("a"), [RunId(1), RunId(2)]);
            assert_eq!(list.running_on("b"), [RunId(3)]);
            assert!(list.runs().is_empty());
            for id in [1, 2, 3] {
                assert!(list.excluded_devices(RunId(id)).is_empty());
            }
        }
        Ok(())
    }

    #[test]
    fn a_device_named_twice_is_recorded_once() -> R {
        let (_dir, mut core, mut list) = setup("twice")?;
        let before = core.events_after(0).len() as u64;
        let returned = return_lost_runs(&mut core, &mut list, &[lost("a"), lost("a")])?;
        assert_eq!(returned, [RunId(1), RunId(2)]);
        assert_eq!(core.events_after(before).len(), 2);
        Ok(())
    }

    #[test]
    fn an_empty_lost_list_records_nothing() -> R {
        let (_dir, mut core, mut list) = setup("empty")?;
        let before = core.events_after(0).len() as u64;
        assert!(return_lost_runs(&mut core, &mut list, &[])?.is_empty());
        assert!(core.events_after(before).is_empty());
        assert!(list.runs().is_empty());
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
        let (_dir, mut core, mut list) = setup("sweep")?;
        let mut pool = pool_ab()?;
        let (gone, returned) = sweep_and_return(&mut core, &mut pool, &mut list, 1010, 100)?;
        assert_eq!(gone.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["a"]);
        assert_eq!(returned, [RunId(1), RunId(2)]);
        assert_eq!(kinds(&core), ["device_vanished", "run_returned", "run_returned"]);
        assert_eq!(list.runs().len(), 2);
        assert!(list.excluded_devices(RunId(3)).is_empty());
        Ok(())
    }

    #[test]
    fn a_failed_sweep_write_leaves_pool_and_list_as_before() -> R {
        let cases: [(&str, u64, &[&str]); 2] = [
            ("fail-vanished", 0, &["note"]),
            ("fail-returned", 2, &["note", "device_vanished", "run_returned"]),
        ];
        for (name, n, written) in cases {
            let (_dir, mut core, mut list) = setup(name)?;
            let mut pool = pool_ab()?;
            let mut last = draft_in("kapel", "note", Role::Program, None, json!({}));
            last.seq = u64::MAX - n;
            core.append(last)?;
            assert!(sweep_and_return(&mut core, &mut pool, &mut list, 1010, 100).is_err());
            assert_eq!(kinds(&core), written);
            let a = DeviceId::new("a").map_err(|e| e.to_string())?;
            assert_eq!(pool.state(&a), Some(kapel_device::PoolState::InPool));
            assert_eq!(list.running_on("a"), [RunId(1), RunId(2)]);
            assert_eq!(list.running_on("b"), [RunId(3)]);
            assert!(list.runs().is_empty());
            for id in [1, 2, 3] {
                assert!(list.excluded_devices(RunId(id)).is_empty());
            }
        }
        Ok(())
    }

    #[test]
    fn a_second_sweep_records_nothing() -> R {
        let (_dir, mut core, mut list) = setup("again")?;
        let mut pool = pool_ab()?;
        sweep_and_return(&mut core, &mut pool, &mut list, 1010, 100)?;
        let (gone, returned) = sweep_and_return(&mut core, &mut pool, &mut list, 1020, 100)?;
        assert!((gone.is_empty(), returned.is_empty()) == (true, true));
        assert_eq!(kinds(&core).len(), 3);
        Ok(())
    }

    #[test]
    fn nothing_silent_records_nothing() -> R {
        let (_dir, mut core, mut list) = setup("quiet")?;
        let mut pool = pool_ab()?;
        let (gone, returned) = sweep_and_return(&mut core, &mut pool, &mut list, 1010, 10_000)?;
        assert!(gone.is_empty() && returned.is_empty());
        assert!(kinds(&core).is_empty());
        assert!(list.runs().is_empty());
        Ok(())
    }
}
