//! A vanished device that answers again: checked on itself and journaled back into the pool (R-062, R-063).

use std::collections::BTreeMap;

use kapel_core::core::{Core, CoreError};
use kapel_device::{DeviceCard, DeviceId, Pool, PoolState};
use kapel_wire::device::device_event;
use serde_json::{Value, json};

/// The check performed on a device that answers again.
pub trait Recheck {
    /// None: no answer. Ok: the check passed, with the card data of a `device_added` event.
    /// Err: the reason the card is not confirmed.
    fn recheck(&mut self, card: &DeviceCard) -> Option<Result<Value, String>>;
}

/// Remembers the last journaled reason of each rejected device, so it is not repeated.
#[derive(Default)]
pub struct Returns {
    rejected: BTreeMap<String, String>,
}

impl Returns {
    /// R-062, R-063: rechecks every device of `vanished_before` that answered the probe (its state is
    /// checking), journals the outcome and returns the devices taken back.
    pub fn bring_back(
        &mut self,
        core: &mut Core,
        pool: &Pool,
        vanished_before: &[String],
        check: &mut dyn Recheck,
    ) -> Result<Vec<String>, CoreError> {
        let mut back = Vec::new();
        for name in vanished_before {
            let Ok(id) = DeviceId::new(name.as_str()) else {
                continue;
            };
            if pool.state(&id) != Some(PoolState::Checking) {
                continue;
            }
            let Some(card) = pool.card(&id) else { continue };
            match check.recheck(card) {
                Some(Ok(data)) => {
                    core.batch(|core| {
                        core.record(device_event("device_added", &id, data))?;
                        core.record(device_event("device_confirmed", &id, json!({})))?;
                        Ok::<_, CoreError>(())
                    })?;
                    self.rejected.remove(name);
                    back.push(name.clone());
                }
                Some(Err(reason)) if self.rejected.get(name) != Some(&reason) => {
                    core.record(device_event("device_rejected", &id, json!({ "reason": reason })))?;
                    self.rejected.insert(name.clone(), reason);
                }
                None | Some(Err(_)) => {}
            }
        }
        Ok(back)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devjournal::card_data;
    use kapel_device::vanish::heartbeat;
    use kapel_device::{Verdict, parse_devices};
    use kapel_wire::device::rebuild_pool;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Answers every question the same way and counts them.
    struct Says(Option<Result<Value, String>>, usize);

    impl Recheck for Says {
        fn recheck(&mut self, _card: &DeviceCard) -> Option<Result<Value, String>> {
            self.1 += 1;
            self.0.clone()
        }
    }

    /// A journal and a live pool where device `a` vanished and, if `answered`, answered the probe.
    fn setup(name: &str, answered: bool) -> Result<(Core, Pool, DeviceCard), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-devreturn-{}-{name}.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        let mut core = Core::open(&path)?;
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
        Ok((core, pool, card))
    }

    /// The events recorded after the loss of the device.
    fn new_events(core: &Core) -> Vec<(String, Option<Value>)> {
        let events = core.events_after(0).iter().map(|r| r.event());
        let after = events.skip_while(|e| e.kind != "device_vanished").skip(1);
        after.map(|e| (e.kind.clone(), e.data.clone())).collect()
    }

    #[test]
    fn a_device_that_passes_the_check_is_taken_back() -> R {
        let (mut core, pool, card) = setup("back", true)?;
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
        let (mut core, pool, card) = setup("rejected", true)?;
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
        let (mut core, pool, _) = setup("silent", true)?;
        let mut check = Says(None, 0);
        let back = Returns::default().bring_back(&mut core, &pool, &["a".to_owned()], &mut check)?;
        assert!(back.is_empty() && new_events(&core).is_empty());
        assert_eq!(check.1, 1);
        Ok(())
    }

    #[test]
    fn a_device_that_did_not_answer_the_probe_is_not_asked() -> R {
        let (mut core, pool, _) = setup("vanished", false)?;
        let mut check = Says(Some(Err("x".to_owned())), 0);
        let back = Returns::default().bring_back(&mut core, &pool, &["a".to_owned()], &mut check)?;
        assert!(back.is_empty() && new_events(&core).is_empty());
        assert_eq!(check.1, 0);
        Ok(())
    }
}
