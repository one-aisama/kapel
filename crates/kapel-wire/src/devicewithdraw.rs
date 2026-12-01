//! The owner's withdrawal of a device is journaled and applied (R-137, R-099, R-124).

use crate::device::device_event;
use kapel_core::core::{Core, CoreError};
use kapel_device::{DeviceId, Pool, PoolState};
use kapel_model::Role;
use kapel_runs::list::RunList;
use kapel_runs::run::RunId;
use serde_json::json;

/// Why a device was not withdrawn.
#[derive(Debug, thiserror::Error)]
pub enum DeviceWithdrawError {
    #[error("the device is unknown")]
    UnknownDevice,
    #[error("the device is already withdrawn")]
    AlreadyWithdrawn,
    #[error("{0}")]
    Core(#[from] CoreError),
}

/// R-137, R-099, R-124: the owner withdraws a device; waiting runs pinned to it lose the pin and their ids are
/// returned. Runs already going are untouched.
/// Journal first: the pool and the list change only after every event is written, so on an error they stay as before.
/// The journal is append-only, so events written before the failing one stay.
pub fn withdraw_device(
    core: &mut Core,
    pool: &mut Pool,
    list: &mut RunList,
    id: &DeviceId,
) -> Result<Vec<RunId>, DeviceWithdrawError> {
    match pool.state(id) {
        None => return Err(DeviceWithdrawError::UnknownDevice),
        Some(PoolState::Retired) => return Err(DeviceWithdrawError::AlreadyWithdrawn),
        Some(_) => {}
    }
    let mut retired = device_event("device_retired", id, json!({}));
    retired.who.role = Role::Owner;
    core.record(retired)?;
    for run in list.pinned_to(id.as_str()) {
        core.record(device_event("run_unpinned", id, json!({"run": run.0})))?;
    }
    // The device is known and not retired, so the pool cannot refuse.
    let _retired = pool.retire(id);
    Ok(list.release_device(id.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::rebuild_pool;
    use crate::testdir::TestDir;
    use kapel_device::fit::{Need, fit};
    use kapel_device::{DeviceCard, Verdict, parse_devices};
    use kapel_runs::list::Run;
    use kapel_runs::run::{ProjectId, Requirements, RunKind};
    use std::collections::BTreeMap;

    type R = Result<(), Box<dyn std::error::Error>>;

    struct Setup {
        _dir: TestDir,
        core: Core,
        cards: Vec<DeviceCard>,
        pool: Pool,
        list: RunList,
    }

    /// Devices `a` and `b` in the pool and journal; runs 1 to 3 wait (2 pinned to `a`), run 4 goes on `a`.
    fn setup(name: &str) -> Result<Setup, Box<dyn std::error::Error>> {
        let dir = TestDir::new("devicewithdraw", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let card = |id: &str| {
            format!(
                "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1.0\"\nmemory_mib = 1024\n\
                 env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
                 [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\ngit = \"2.50\"\n"
            )
        };
        let cards = parse_devices(&format!("{}{}", card("a"), card("b"))).map_err(|e| e.to_string())?;
        let mut pool = Pool::new();
        for card in &cards {
            pool.add(card.clone(), 10).map_err(|e| format!("{e:?}"))?;
            core.record(device_event("device_added", &card.id, json!({})))?;
            pool.apply_check(&card.id, Verdict::Confirmed)
                .map_err(|e| format!("{e:?}"))?;
            core.record(device_event("device_confirmed", &card.id, json!({})))?;
        }
        let mut list = RunList::default();
        for (id, pin) in [(1, None), (2, Some("a")), (3, None), (4, None)] {
            list.enqueue(Run {
                id: RunId(id),
                project: ProjectId("p".to_owned()),
                kind: RunKind::Short,
                requirements: Requirements {
                    device: pin.map(str::to_owned),
                    ..Requirements::default()
                },
                enqueued_at: id,
            });
        }
        list.start(RunId(4), "a").map_err(|e| format!("{e:?}"))?;
        Ok(Setup {
            _dir: dir,
            core,
            cards,
            pool,
            list,
        })
    }

    fn offered(pool: &Pool) -> Result<Vec<DeviceId>, String> {
        let need = Need {
            project: "p".to_owned(),
            os: None,
            programs: Vec::new(),
            memory_mib: 1,
            cores: 1,
        };
        fit(pool, &BTreeMap::new(), &need).map_err(|e| e.label().to_owned())
    }

    #[test]
    fn a_withdrawn_device_frees_the_queue_and_keeps_the_going_run() -> R {
        let mut s = setup("withdraw")?;
        let (a, b) = (s.cards[0].id.clone(), s.cards[1].id.clone());
        let before = s.core.events_after(0).len();
        let released = withdraw_device(&mut s.core, &mut s.pool, &mut s.list, &a)?;
        assert_eq!(released, [RunId(2)]);
        assert_eq!(s.list.running_on("a"), [RunId(4)]);
        assert!(s.list.pinned_to("a").is_empty());
        assert_eq!(s.list.runs().len(), 3);
        let events: Vec<_> = s.core.events_after(0)[before..].iter().map(|r| r.event()).collect();
        let seen: Vec<_> = events
            .iter()
            .map(|e| (e.kind.as_str(), e.who.role, e.device.as_deref(), e.data.clone()))
            .collect();
        assert_eq!(
            seen,
            [
                ("device_retired", Role::Owner, Some("a"), Some(json!({}))),
                ("run_unpinned", Role::Program, Some("a"), Some(json!({"run": 2}))),
            ]
        );
        assert_eq!(offered(&s.pool)?, [b]);
        let rebuilt = rebuild_pool(&s.cards, s.core.events_after(0));
        assert_eq!(rebuilt.state(&a), Some(PoolState::Retired));
        Ok(())
    }
}
