//! Devices that stay in the pool are checked again on a cadence (R-062).

use std::collections::BTreeMap;

use kapel_core::core::{Core, CoreError};
use kapel_device::{DeviceId, Pool, PoolState};
use kapel_wire::device::device_event;
use serde_json::{Value, json};

use crate::devreturn::Recheck;
use crate::offturn::Pending;

/// The repeated checks of the devices in the pool.
pub struct PoolChecks {
    check: Box<dyn Recheck + Send>,
    /// When each device was last checked, in seconds.
    checked: BTreeMap<String, u64>,
    /// The running checks, at most one per device.
    pending: Pending<Option<Result<Value, String>>>,
}

impl PoolChecks {
    pub fn new(check: Box<dyn Recheck + Send>) -> Self {
        Self {
            check,
            checked: BTreeMap::new(),
            pending: Pending::new(),
        }
    }

    /// R-062: journals the checks that have ended and starts those that are due, `every` seconds after the
    /// last one; the local device is not checked here. True when a rejection was recorded.
    pub fn tick(&mut self, core: &mut Core, pool: &Pool, now: u64, every: u64) -> Result<bool, CoreError> {
        let mut recorded = false;
        for (name, ended) in self.pending.finished() {
            if let Some(Some(outcome)) = ended {
                recorded |= journal(core, pool, &name, outcome)?;
            }
        }
        for name in pool.in_pool_ids() {
            let due = self.checked.get(name).is_none_or(|at| now.saturating_sub(*at) >= every);
            if name == "local" || !due || self.pending.is_running(name) {
                continue;
            }
            let Ok(id) = DeviceId::new(name) else { continue };
            let Some(card) = pool.card(&id) else { continue };
            if let Some(job) = self.check.job(card) {
                // A thread that cannot start leaves the check due.
                if self.pending.start(name, job) {
                    self.checked.insert(name.to_owned(), now);
                }
            } else {
                self.checked.insert(name.to_owned(), now);
                if let Some(outcome) = self.check.recheck(card) {
                    recorded |= journal(core, pool, name, outcome)?;
                }
            }
        }
        Ok(recorded)
    }
}

/// Records `device_rejected` for a failed check of a device that is still in the pool.
fn journal(core: &mut Core, pool: &Pool, name: &str, outcome: Result<Value, String>) -> Result<bool, CoreError> {
    let (Ok(id), Err(reason)) = (DeviceId::new(name), outcome) else {
        return Ok(false);
    };
    if pool.state(&id) != Some(PoolState::InPool) {
        return Ok(false);
    }
    core.record(device_event("device_rejected", &id, json!({ "reason": reason })))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devreturn::RecheckJob;
    use kapel_device::{DeviceCard, parse_devices};
    use kapel_wire::device::rebuild_pool;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Gives every check the answer `.0`, as a job if `.1` and else in place, and counts the checks in `.2`.
    struct Says(Option<Result<Value, String>>, bool, Arc<AtomicUsize>);

    impl Recheck for Says {
        fn recheck(&mut self, _card: &DeviceCard) -> Option<Result<Value, String>> {
            self.2.fetch_add(1, Ordering::SeqCst);
            self.0.clone()
        }

        fn job(&mut self, _card: &DeviceCard) -> Option<RecheckJob> {
            if !self.1 {
                return None;
            }
            self.2.fetch_add(1, Ordering::SeqCst);
            let answer = self.0.clone();
            Some(Box::new(move || answer))
        }
    }

    /// A journal where devices `a` and `local` entered the pool, and their cards.
    fn setup(name: &str) -> Result<(Core, Vec<DeviceCard>), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-poolcheck-{}-{name}.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        let mut core = Core::open(&path)?;
        let card = |id: &str| {
            format!(
                "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1.0\"\nmemory_mib = 1024\n\
                 env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
                 [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\n"
            )
        };
        let cards = parse_devices(&format!("{}{}", card("a"), card("local"))).map_err(|e| e.to_string())?;
        for card in &cards {
            for kind in ["device_added", "device_confirmed"] {
                core.record(device_event(kind, &card.id, json!({})))?;
            }
        }
        Ok((core, cards))
    }

    fn checks(answer: Option<Result<Value, String>>, as_job: bool) -> (PoolChecks, Arc<AtomicUsize>) {
        let asked = Arc::new(AtomicUsize::new(0));
        let says = Says(answer, as_job, asked.clone());
        (PoolChecks::new(Box::new(says)), asked)
    }

    /// One tick on the pool as the journal left it, then waits for its job and ticks again at the same time.
    fn round(checks: &mut PoolChecks, core: &mut Core, cards: &[DeviceCard], now: u64) -> Result<bool, CoreError> {
        let pool = rebuild_pool(cards, core.events_after(0));
        let first = checks.tick(core, &pool, now, 100)?;
        while checks.pending.is_running("a") {
            std::thread::yield_now();
        }
        let pool = rebuild_pool(cards, core.events_after(0));
        Ok(checks.tick(core, &pool, now, 100)? || first)
    }

    #[test]
    fn a_rejected_device_leaves_the_pool_with_one_event() -> R {
        for as_job in [false, true] {
            let (mut core, cards) = setup(&format!("rejected-{as_job}"))?;
            let (mut checks, asked) = checks(Some(Err("memory_overstated".to_owned())), as_job);
            assert!(round(&mut checks, &mut core, &cards, 10)?);
            assert!(!round(&mut checks, &mut core, &cards, 500)?);
            let events = core.events_after(0).iter().map(|r| r.event());
            let rejected: Vec<_> = events.filter(|e| e.kind == "device_rejected").collect();
            assert_eq!(rejected.len(), 1);
            assert_eq!(rejected[0].data, Some(json!({"reason": "memory_overstated"})));
            assert_eq!(rebuild_pool(&cards, core.events_after(0)).in_pool_ids(), ["local"]);
            assert_eq!(asked.load(Ordering::SeqCst), 1);
        }
        Ok(())
    }

    #[test]
    fn a_confirmed_or_silent_device_stays_and_waits_for_the_cadence() -> R {
        for (index, answer) in [Some(Ok(json!({}))), None].into_iter().enumerate() {
            for as_job in [false, true] {
                let (mut core, cards) = setup(&format!("stays-{index}-{as_job}"))?;
                let before = core.events_after(0).len();
                let (mut checks, asked) = checks(answer.clone(), as_job);
                for (now, total) in [(10, 1), (109, 1), (110, 2)] {
                    assert!(!round(&mut checks, &mut core, &cards, now)?);
                    assert_eq!(asked.load(Ordering::SeqCst), total, "at {now}");
                }
                assert_eq!(core.events_after(0).len(), before);
            }
        }
        Ok(())
    }
}
