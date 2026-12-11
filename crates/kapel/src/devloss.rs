//! A lost device: the sweep of silent devices, the return of their runs and the release of the pins (R-063, R-137).

use crate::runmirror::RunMirror;
use kapel_core::core::{Core, CoreError};
use kapel_device::Pool;
use kapel_runs::run::RunId;
use kapel_wire::run::sweep_and_return;
use kapel_wire::withdrawnsweep::sweep_withdrawn_and_return;

/// The devices lost in one sweep and the runs that went back to waiting; no unit counts as failed for it.
pub struct Lost {
    pub devices: Vec<String>,
    pub returned: Vec<RunId>,
}

/// R-063, R-064, R-115: records the devices silent past `threshold_secs`, pool devices first, then withdrawn ones,
/// and returns their going runs to waiting with no result.
pub fn sweep(
    core: &mut Core,
    pool: &mut Pool,
    mirror: &mut RunMirror,
    now: u64,
    threshold_secs: u64,
) -> Result<Lost, CoreError> {
    let (vanished, mut returned) = sweep_and_return(core, pool, &mut mirror.list, now, threshold_secs)?;
    let (withdrawn, again) = sweep_withdrawn_and_return(core, pool, &mut mirror.list, now, threshold_secs)?;
    returned.extend(again);
    let devices = vanished.into_iter().chain(withdrawn).map(|v| v.id).collect();
    Ok(Lost { devices, returned })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_device::{PoolState, Verdict, parse_devices};
    use kapel_metrics::kind;
    use kapel_wire::runevents::{record_run_queued, record_run_started};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A journal with run 1 going on device `a`, a mirror rebuilt from it, and a pool with `a` (seen at 10) and `b`.
    fn setup(
        name: &str,
        withdraw: bool,
    ) -> Result<(Core, Pool, RunMirror, kapel_model::testdir::TestDir), Box<dyn std::error::Error>> {
        let dir = kapel_model::testdir::TestDir::new(&format!("devloss-{name}"))?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_started(&mut core, "p", RunId(1), "U-1", "a")?;
        let card = |id: &str| {
            format!(
                "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1.0\"\nmemory_mib = 1024\n\
                 env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
                 [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\n"
            )
        };
        let cards = parse_devices(&format!("{}{}", card("a"), card("b"))).map_err(|e| e.to_string())?;
        let mut pool = Pool::new();
        for (card, seen) in cards.iter().zip([10, 1000]) {
            pool.add(card.clone(), seen).map_err(|e| format!("{e:?}"))?;
            pool.apply_check(&card.id, Verdict::Confirmed)
                .map_err(|e| format!("{e:?}"))?;
        }
        if withdraw {
            pool.retire(&cards[0].id).map_err(|e| format!("{e:?}"))?;
        }
        let mirror = RunMirror::from_events(core.events_after(0), "p");
        Ok((core, pool, mirror, dir))
    }

    fn lost_kinds(core: &Core, from: u64) -> Vec<String> {
        core.events_after(from).iter().map(|r| r.event().kind.clone()).collect()
    }

    #[test]
    fn a_silent_pool_device_vanishes_and_its_run_waits_elsewhere() -> R {
        let (mut core, mut pool, mut mirror, _dir) = setup("pool", false)?;
        let before = core.events_after(0).last().map_or(0, |r| r.event().seq);
        let lost = sweep(&mut core, &mut pool, &mut mirror, 1000, 100)?;
        assert_eq!((lost.devices, lost.returned), (vec!["a".to_owned()], vec![RunId(1)]));
        assert_eq!(lost_kinds(&core, before), ["device_vanished", "run_returned"]);
        assert!(!lost_kinds(&core, 0).contains(&kind::STATUS.to_owned()));
        assert_eq!(mirror.list.runs().len(), 1);
        assert_eq!(mirror.list.excluded_devices(RunId(1)), ["a".to_owned()]);
        let a = kapel_device::DeviceId::new("a").map_err(|e| e.to_string())?;
        assert_eq!(pool.state(&a), Some(PoolState::Vanished));
        Ok(())
    }

    #[test]
    fn a_silent_withdrawn_device_loses_its_run_after_a_rebuilt_mirror() -> R {
        let (mut core, mut pool, mut mirror, _dir) = setup("withdrawn", true)?;
        let before = core.events_after(0).last().map_or(0, |r| r.event().seq);
        let lost = sweep(&mut core, &mut pool, &mut mirror, 1000, 100)?;
        assert_eq!((lost.devices, lost.returned), (vec!["a".to_owned()], vec![RunId(1)]));
        assert_eq!(lost_kinds(&core, before)[0], "device_vanished");
        assert!(!lost_kinds(&core, 0).contains(&kind::STATUS.to_owned()));
        assert_eq!(mirror.list.excluded_devices(RunId(1)), ["a".to_owned()]);
        Ok(())
    }

    #[test]
    fn a_device_that_is_not_silent_changes_nothing() -> R {
        let (mut core, mut pool, mut mirror, _dir) = setup("fresh", false)?;
        let before = core.events_after(0).len();
        let lost = sweep(&mut core, &mut pool, &mut mirror, 50, 100)?;
        assert!(lost.devices.is_empty() && lost.returned.is_empty());
        assert_eq!(core.events_after(0).len(), before);
        assert_eq!(mirror.list.running_on("a"), [RunId(1)]);
        Ok(())
    }
}
