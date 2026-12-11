//! A vanished device that answers again: checked on itself and journaled back into the pool (R-062, R-063).

use std::collections::{BTreeMap, BTreeSet};

use kapel_core::core::{Core, CoreError};
use kapel_device::{DeviceCard, DeviceId, Pool, PoolState};
use kapel_wire::device::device_event;
use serde_json::{Value, json};

use crate::offturn::Pending;

/// A check that runs off the core's turn; it says what [`Recheck::recheck`] says.
pub type RecheckJob = Box<dyn FnOnce() -> Option<Result<Value, String>> + Send>;

/// The check performed on a device that answers again.
pub trait Recheck {
    /// None: no answer. Ok: the check passed, with the card data of a `device_added` event.
    /// Err: the reason the card is not confirmed.
    fn recheck(&mut self, card: &DeviceCard) -> Option<Result<Value, String>>;

    /// R-010: the same check as a job for its own thread; None: it is checked in place.
    fn job(&mut self, _card: &DeviceCard) -> Option<RecheckJob> {
        None
    }
}

/// Remembers the last journaled reason of each rejected device, so it is not repeated.
#[derive(Default)]
pub struct Returns {
    rejected: BTreeMap<String, String>,
    /// The running checks, at most one per device.
    pending: Pending<Option<Result<Value, String>>>,
    /// The devices a check of which ended without taking them back.
    failed: BTreeSet<String>,
}

impl Returns {
    /// Whether a check of `name` got no answer or was refused.
    pub fn failed(&self, name: &str) -> bool {
        self.failed.contains(name)
    }

    /// R-062, R-063: journals the checks that have ended and rechecks every device of `vanished_before`
    /// that answered the probe (its state is checking); returns the devices taken back.
    pub fn bring_back(
        &mut self,
        core: &mut Core,
        pool: &Pool,
        vanished_before: &[String],
        check: &mut dyn Recheck,
    ) -> Result<Vec<String>, CoreError> {
        let mut back = Vec::new();
        for (name, ended) in self.pending.finished() {
            let Ok(id) = DeviceId::new(name.as_str()) else {
                continue;
            };
            // A rebuilt pool shows the device vanished until it answers again; a withdrawn one is dropped.
            let out = matches!(pool.state(&id), Some(PoolState::Checking | PoolState::Vanished));
            if !matches!(ended, Some(Some(Ok(_)))) {
                self.failed.insert(name.clone());
            }
            let Some(Some(outcome)) = ended else { continue };
            if out && self.journal(core, &id, outcome)? {
                back.push(name);
            }
        }
        for name in vanished_before {
            let Ok(id) = DeviceId::new(name.as_str()) else {
                continue;
            };
            let busy = back.contains(name) || self.pending.is_running(name);
            if busy || pool.state(&id) != Some(PoolState::Checking) {
                continue;
            }
            let Some(card) = pool.card(&id) else { continue };
            if let Some(job) = check.job(card) {
                // A thread that cannot start is tried again when the device answers next.
                self.pending.start(name, job);
            } else {
                let outcome = check.recheck(card);
                if !matches!(outcome, Some(Ok(_))) {
                    self.failed.insert(name.clone());
                }
                if let Some(outcome) = outcome
                    && self.journal(core, &id, outcome)?
                {
                    back.push(name.clone());
                }
            }
        }
        Ok(back)
    }

    /// Journals the outcome of a check; true when the device is taken back.
    fn journal(&mut self, core: &mut Core, id: &DeviceId, outcome: Result<Value, String>) -> Result<bool, CoreError> {
        let name = id.as_str();
        match outcome {
            Ok(data) => {
                core.batch(|core| {
                    core.record(device_event("device_added", id, data))?;
                    core.record(device_event("device_confirmed", id, json!({})))?;
                    Ok::<_, CoreError>(())
                })?;
                self.rejected.remove(name);
                return Ok(true);
            }
            Err(reason) if self.rejected.get(name) != Some(&reason) => {
                core.record(device_event("device_rejected", id, json!({ "reason": reason })))?;
                self.rejected.insert(name.to_owned(), reason);
            }
            Err(_) => {}
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devjournal::card_data;
    use kapel_device::vanish::heartbeat;
    use kapel_device::{Verdict, parse_devices};
    use kapel_wire::device::rebuild_pool;
    use std::sync::mpsc;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Answers every question the same way and counts them.
    struct Says(Option<Result<Value, String>>, usize);

    impl Recheck for Says {
        fn recheck(&mut self, _card: &DeviceCard) -> Option<Result<Value, String>> {
            self.1 += 1;
            self.0.clone()
        }
    }

    /// Its one job blocks until released; counts the jobs asked for.
    struct Blocks(Option<mpsc::Receiver<()>>, usize);

    impl Recheck for Blocks {
        fn recheck(&mut self, _card: &DeviceCard) -> Option<Result<Value, String>> {
            None
        }

        fn job(&mut self, card: &DeviceCard) -> Option<RecheckJob> {
            self.1 += 1;
            let (wait, data) = (self.0.take()?, card_data(card));
            Some(Box::new(move || wait.recv().ok().map(|()| Ok(data))))
        }
    }

    #[test]
    fn a_blocked_check_is_journaled_on_a_later_round_unless_the_device_is_retired() -> R {
        for retired in [false, true] {
            let (mut core, mut pool, card, _dir) = setup(&format!("blocked-{retired}"), true)?;
            let (release, wait) = mpsc::channel();
            let mut check = Blocks(Some(wait), 0);
            let (mut returns, ids) = (Returns::default(), ["a".to_owned()]);
            for _ in 0..2 {
                assert!(returns.bring_back(&mut core, &pool, &ids, &mut check)?.is_empty());
            }
            assert!(new_events(&core).is_empty());
            assert_eq!(check.1, 1);
            if retired {
                pool.retire(&card.id).map_err(|e| format!("{e:?}"))?;
            } else {
                pool.restore(&card.id, PoolState::Vanished, 3)
                    .map_err(|e| format!("{e:?}"))?;
            }
            release.send(())?;
            while returns.pending.is_running("a") {
                std::thread::yield_now();
            }
            for _ in 0..2 {
                returns.bring_back(&mut core, &pool, &ids, &mut check)?;
            }
            let kinds: Vec<String> = new_events(&core).into_iter().map(|(kind, _)| kind).collect();
            let expected: &[&str] = if retired {
                &[]
            } else {
                &["device_added", "device_confirmed"]
            };
            assert_eq!(kinds, expected);
        }
        Ok(())
    }

    /// A journal and a live pool where device `a` vanished and, if `answered`, answered the probe.
    fn setup(
        name: &str,
        answered: bool,
    ) -> Result<(Core, Pool, DeviceCard, kapel_model::testdir::TestDir), Box<dyn std::error::Error>> {
        let dir = kapel_model::testdir::TestDir::new(&format!("devreturn-{name}"))?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let text = "[[device]]\nid = \"a\"\nos = \"linux\"\nos_version = \"1.0\"\nmemory_mib = 1024\n\
                    env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
                    [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\n";
        let card = parse_devices(text).map_err(|e| e.to_string())?.remove(0);
        let mut pool = Pool::new();
        pool.add(card.clone(), 1).map_err(|e| format!("{e:?}"))?;
        pool.apply_check(&card.id, Verdict::Confirmed)
            .map_err(|e| format!("{e:?}"))?;
        pool.restore(&card.id, PoolState::Vanished, 1)
            .map_err(|e| format!("{e:?}"))?;
        for kind in ["device_added", "device_confirmed", "device_vanished"] {
            core.record(device_event(kind, &card.id, json!({})))?;
        }
        if answered {
            heartbeat(&mut pool, &card.id, 2).map_err(|e| format!("{e:?}"))?;
        }
        Ok((core, pool, card, dir))
    }

    /// The events recorded after the loss of the device.
    fn new_events(core: &Core) -> Vec<(String, Option<Value>)> {
        let events = core.events_after(0).iter().map(|r| r.event());
        let after = events.skip_while(|e| e.kind != "device_vanished").skip(1);
        after.map(|e| (e.kind.clone(), e.data.clone())).collect()
    }

    #[test]
    fn a_device_that_passes_the_check_is_taken_back() -> R {
        let (mut core, pool, card, _dir) = setup("back", true)?;
        let mut check = Says(Some(Ok(card_data(&card))), 0);
        let back = Returns::default().bring_back(&mut core, &pool, &["a".to_owned()], &mut check)?;
        assert_eq!(back, ["a"]);
        let added = ("device_added".to_owned(), Some(card_data(&card)));
        assert_eq!(
            new_events(&core),
            [added, ("device_confirmed".to_owned(), Some(json!({})))]
        );
        assert_eq!(rebuild_pool(&[card], core.events_after(0)).in_pool_ids(), ["a"]);
        Ok(())
    }

    #[test]
    fn the_same_reason_is_rejected_once_until_the_device_is_taken_back() -> R {
        let (mut core, pool, card, _dir) = setup("rejected", true)?;
        let mut returns = Returns::default();
        let ids = ["a".to_owned()];
        let mut check = Says(Some(Err("memory_overstated".to_owned())), 0);
        for _ in 0..2 {
            assert!(returns.bring_back(&mut core, &pool, &ids, &mut check)?.is_empty());
        }
        let reason = Some(json!({"reason": "memory_overstated"}));
        assert_eq!(new_events(&core), [("device_rejected".to_owned(), reason)]);
        returns.bring_back(&mut core, &pool, &ids, &mut Says(Some(Ok(card_data(&card))), 0))?;
        returns.bring_back(&mut core, &pool, &ids, &mut check)?;
        assert_eq!(new_events(&core).len(), 4);
        Ok(())
    }

    #[test]
    fn no_answer_records_nothing() -> R {
        let (mut core, pool, _, _dir) = setup("silent", true)?;
        let mut check = Says(None, 0);
        let back = Returns::default().bring_back(&mut core, &pool, &["a".to_owned()], &mut check)?;
        assert!(back.is_empty() && new_events(&core).is_empty());
        assert_eq!(check.1, 1);
        Ok(())
    }

    #[test]
    fn a_device_that_did_not_answer_the_probe_is_not_asked() -> R {
        let (mut core, pool, _, _dir) = setup("vanished", false)?;
        let mut check = Says(Some(Err("x".to_owned())), 0);
        let back = Returns::default().bring_back(&mut core, &pool, &["a".to_owned()], &mut check)?;
        assert!(back.is_empty() && new_events(&core).is_empty());
        assert_eq!(check.1, 0);
        Ok(())
    }
}
