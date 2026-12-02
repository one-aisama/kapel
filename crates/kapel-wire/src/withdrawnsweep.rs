//! The loop's sweep of withdrawn devices: a silent one is lost and its going runs return (R-063, R-064, R-137, R-099).

use crate::device::record_vanished;
use crate::run::return_lost_runs;
use crate::withdrawnruns::unpin_withdrawn;
use kapel_core::core::{Core, CoreError};
use kapel_device::Pool;
use kapel_device::silent::{retired_ids, silent_withdrawn};
use kapel_device::vanish::Vanished;
use kapel_runs::list::RunList;
use kapel_runs::run::RunId;

/// R-063, R-064, R-137, R-099: records `device_vanished` for each withdrawn device that went silent with going
/// runs, returns those runs to waiting and releases the pins to withdrawn devices. Gives the lost devices and
/// the returned run ids. The pool does not change: a lost device stays withdrawn.
/// The journal is append-only, so events written before a failing one stay.
pub fn sweep_withdrawn_and_return(
    core: &mut Core,
    pool: &Pool,
    list: &mut RunList,
    now: u64,
    threshold_secs: u64,
) -> Result<(Vec<Vanished>, Vec<RunId>), CoreError> {
    let mut with_going_runs = retired_ids(pool);
    with_going_runs.retain(|id| !list.running_on(id).is_empty());
    let lost = silent_withdrawn(pool, &with_going_runs, now, threshold_secs);
    record_vanished(core, &lost)?;
    let returned = return_lost_runs(core, list, &lost)?;
    unpin_withdrawn(core, pool, list)?;
    Ok((lost, returned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{device_event, rebuild_pool};
    use crate::testdir::TestDir;
    use kapel_device::{DeviceCard, DeviceId, PoolState, Verdict, parse_devices};
    use kapel_runs::device::{DeviceView, Placement, place};
    use kapel_runs::list::Run;
    use kapel_runs::run::{Os, ProjectId, Requirements, RunKind};
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    struct Setup {
        _dir: TestDir,
        core: Core,
        cards: Vec<DeviceCard>,
        pool: Pool,
        list: RunList,
    }

    /// Device `a`, last seen at 10 and withdrawn, with run 1 going on it and pinned to it; all journaled.
    fn setup(name: &str) -> Result<Setup, Box<dyn std::error::Error>> {
        let dir = TestDir::new("withdrawnsweep", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let text = "[[device]]\nid = \"a\"\nos = \"linux\"\nos_version = \"1.0\"\nmemory_mib = 1024\n\
                    env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
                    [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\n";
        let cards = parse_devices(text).map_err(|e| e.to_string())?;
        let a = DeviceId::new("a").map_err(|e| e.to_string())?;
        let mut pool = Pool::new();
        pool.add(cards[0].clone(), 10).map_err(|e| format!("{e:?}"))?;
        pool.apply_check(&a, Verdict::Confirmed).map_err(|e| format!("{e:?}"))?;
        pool.retire(&a).map_err(|e| format!("{e:?}"))?;
        for kind in ["device_added", "device_confirmed", "device_retired"] {
            core.record(device_event(kind, &a, json!({})))?;
        }
        let mut list = RunList::default();
        list.enqueue(Run {
            id: RunId(1),
            project: ProjectId("p".to_owned()),
            kind: RunKind::Short,
            requirements: Requirements {
                device: Some("a".to_owned()),
                ..Requirements::default()
            },
            enqueued_at: 1,
        });
        list.start(RunId(1), "a").map_err(|e| format!("{e:?}"))?;
        Ok(Setup {
            _dir: dir,
            core,
            cards,
            pool,
            list,
        })
    }

    #[test]
    fn a_silent_withdrawn_device_is_lost_and_its_run_returns_without_a_pin() -> R {
        let mut s = setup("silent")?;
        let before = s.core.events_after(0).len();
        let (lost, returned) = sweep_withdrawn_and_return(&mut s.core, &s.pool, &mut s.list, 1000, 100)?;
        assert_eq!(lost.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["a"]);
        assert_eq!(returned, [RunId(1)]);
        let events = s.core.events_after(0)[before..].iter().map(|r| r.event());
        assert_eq!(
            events.map(|e| e.kind.as_str()).collect::<Vec<_>>(),
            ["device_vanished", "run_returned", "run_unpinned"]
        );
        assert!(s.list.running_on("a").is_empty());
        let need = s.list.runs()[0].requirements.clone();
        assert_eq!(need.device, None);
        let other = [DeviceView {
            name: "b".to_owned(),
            os: Os::Linux,
            programs: Default::default(),
            total_memory_mb: 8000,
            free_memory_mb: 8000,
            free_cpu_percent: 80,
        }];
        let exclude = s.list.excluded_devices(RunId(1));
        assert_eq!(place(&need, &other, 10, exclude), Placement::On(0));
        let rebuilt = rebuild_pool(&s.cards, s.core.events_after(0));
        for pool in [&s.pool, &rebuilt] {
            assert_eq!(pool.state(&s.cards[0].id), Some(PoolState::Retired));
        }
        let again = sweep_withdrawn_and_return(&mut s.core, &s.pool, &mut s.list, 2000, 100)?;
        assert_eq!(again, (vec![], vec![]));
        assert_eq!(s.core.events_after(0).len(), before + 3);
        Ok(())
    }

    #[test]
    fn a_fresh_withdrawn_device_records_nothing() -> R {
        let mut s = setup("fresh")?;
        let before = s.core.events_after(0).len();
        let swept = sweep_withdrawn_and_return(&mut s.core, &s.pool, &mut s.list, 110, 100)?;
        assert_eq!(swept, (vec![], vec![]));
        assert_eq!(s.core.events_after(0).len(), before);
        assert_eq!(s.list.running_on("a"), [RunId(1)]);
        Ok(())
    }
}
