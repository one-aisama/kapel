//! Devices that stay in the pool are checked again on a cadence (R-062).

use std::collections::BTreeMap;

use kapel_core::core::{Core, CoreError};
use kapel_device::{DeviceId, Pool, PoolState};
use kapel_journal::Recorded;
use kapel_metrics::kind;
use kapel_wire::device::device_event;
use serde_json::{Value, json};

use crate::devreturn::Recheck;
use crate::offturn::Pending;

/// R-064: a device that a run came back from is checked this long after its previous check started.
const RETURN_CHECK_SECS: u64 = 30;

/// A run that came back from a device that was not confirmed since.
struct Returned {
    /// The journal number of the latest such return.
    seq: u64,
    /// When the return was first seen or the device was last checked since, in seconds.
    since: u64,
}

/// A check that ended: whether it was the regular one, the return it may confirm, and its answer.
type Ended = (bool, Option<u64>, Option<Result<Value, String>>);

/// The repeated checks of the devices in the pool.
pub struct PoolChecks {
    check: Box<dyn Recheck + Send>,
    /// When the last regular check of each device started, in seconds.
    checked: BTreeMap<String, u64>,
    /// The running checks, at most one per device.
    pending: Pending<Ended>,
    /// The unconfirmed returns by device.
    returned: BTreeMap<String, Returned>,
}

impl PoolChecks {
    pub fn new(check: Box<dyn Recheck + Send>) -> Self {
        Self {
            check,
            checked: BTreeMap::new(),
            pending: Pending::new(),
            returned: BTreeMap::new(),
        }
    }

    /// R-062: journals the checks that have ended and starts those that are due: the regular one `every`
    /// seconds after the last one, and one for an unconfirmed return; the local device is not checked here.
    /// True when a rejection, a confirmation or a changed card was recorded.
    pub fn tick(&mut self, core: &mut Core, pool: &Pool, now: u64, every: u64) -> Result<bool, CoreError> {
        self.note_returns(core.events_after(0), now);
        let mut recorded = false;
        for (name, ended) in self.pending.finished() {
            if let Some(ended) = ended {
                recorded |= self.journal(core, pool, &name, ended)?;
            }
        }
        for name in pool.in_pool_ids() {
            let regular = self.checked.get(name).is_none_or(|at| now.saturating_sub(*at) >= every);
            let returned = self.returned.get(name);
            let confirms = returned
                .filter(|r| now.saturating_sub(r.since) >= RETURN_CHECK_SECS)
                .map(|r| r.seq);
            if name == "local" || !(regular || confirms.is_some()) || self.pending.is_running(name) {
                continue;
            }
            let Ok(id) = DeviceId::new(name) else { continue };
            let Some(card) = pool.card(&id) else { continue };
            if let Some(job) = self.check.job(card) {
                // A thread that cannot start leaves the check due.
                if self.pending.start(name, Box::new(move || (regular, confirms, job()))) {
                    self.started(name, now, regular);
                }
            } else {
                self.started(name, now, regular);
                let answer = self.check.recheck(card);
                recorded |= self.journal(core, pool, name, (regular, confirms, answer))?;
            }
        }
        Ok(recorded)
    }

    /// Keeps `returned` in step with the journal; a new return is first seen `now`.
    fn note_returns(&mut self, events: &[Recorded], now: u64) {
        let mut open = BTreeMap::new();
        for event in events.iter().map(Recorded::event) {
            let Some(device) = event.device.as_deref() else {
                continue;
            };
            match event.kind.as_str() {
                kind::RUN_RETURNED => {
                    open.insert(device, event.seq);
                }
                "device_confirmed" => {
                    open.remove(device);
                }
                _ => {}
            }
        }
        self.returned.retain(|name, r| open.get(name.as_str()) == Some(&r.seq));
        for (name, seq) in open {
            let first = Returned { seq, since: now };
            self.returned.entry(name.to_owned()).or_insert(first);
        }
    }

    fn started(&mut self, name: &str, now: u64, regular: bool) {
        if regular {
            self.checked.insert(name.to_owned(), now);
        }
        if let Some(returned) = self.returned.get_mut(name) {
            returned.since = now;
        }
    }

    /// For a device still in the pool: a passed check confirms the return it was started for, if that is
    /// still the latest one; a passed regular check with no open return records card data that changed;
    /// a failed regular check records `device_rejected`.
    fn journal(&mut self, core: &mut Core, pool: &Pool, name: &str, ended: Ended) -> Result<bool, CoreError> {
        let (regular, confirms, answer) = ended;
        let (Ok(id), Some(outcome)) = (DeviceId::new(name), answer) else {
            return Ok(false);
        };
        if pool.state(&id) != Some(PoolState::InPool) {
            return Ok(false);
        }
        let open = self.returned.get(name).map(|r| r.seq);
        match outcome {
            Ok(data)
                if (confirms.is_some() && confirms == open)
                    || (regular && open.is_none() && added(core.events_after(0), name) != Some(&data)) =>
            {
                core.batch(|core| {
                    core.record(device_event("device_added", &id, data))?;
                    core.record(device_event("device_confirmed", &id, json!({})))?;
                    Ok::<_, CoreError>(())
                })?;
                self.returned.remove(name);
            }
            Err(reason) if regular => {
                core.record(device_event("device_rejected", &id, json!({ "reason": reason })))?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// The card data of the latest `device_added` of the device.
fn added<'a>(events: &'a [Recorded], name: &str) -> Option<&'a Value> {
    let mut events = events.iter().rev().map(Recorded::event);
    let last = events.find(|e| e.kind == "device_added" && e.device.as_deref() == Some(name));
    last.and_then(|e| e.data.as_ref())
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
    fn setup(name: &str) -> Result<(Core, Vec<DeviceCard>, kapel_model::testdir::TestDir), Box<dyn std::error::Error>> {
        let dir = kapel_model::testdir::TestDir::new(&format!("poolcheck-{name}"))?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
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
        Ok((core, cards, dir))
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
            let (mut core, cards, _dir) = setup(&format!("rejected-{as_job}"))?;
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
                let (mut core, cards, _dir) = setup(&format!("stays-{index}-{as_job}"))?;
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

    fn run_returns(core: &mut Core, cards: &[DeviceCard]) -> Result<(), CoreError> {
        for card in cards {
            core.record(device_event(kind::RUN_RETURNED, &card.id, json!({"run": 1})))?;
        }
        Ok(())
    }

    #[test]
    fn a_returned_device_is_confirmed_by_a_check_thirty_seconds_later() -> R {
        for as_job in [false, true] {
            let (mut core, cards, _dir) = setup(&format!("returned-{as_job}"))?;
            run_returns(&mut core, &cards)?;
            let before = core.events_after(0).len();
            let (mut checks, asked) = checks(Some(Ok(json!({"card": 1}))), as_job);
            for (now, total, confirmed) in [(10, 1, false), (39, 1, false), (40, 2, true), (80, 2, false)] {
                assert_eq!(round(&mut checks, &mut core, &cards, now)?, confirmed, "at {now}");
                assert_eq!(asked.load(Ordering::SeqCst), total, "at {now}");
            }
            let events = core.events_after(0).iter().skip(before).map(|r| r.event());
            let new: Vec<_> = events
                .map(|e| (e.kind.as_str(), e.device.as_deref(), e.data.clone()))
                .collect();
            let added = ("device_added", Some("a"), Some(json!({"card": 1})));
            assert_eq!(new, [added, ("device_confirmed", Some("a"), Some(json!({})))]);
        }
        Ok(())
    }

    #[test]
    fn a_failed_check_of_a_returned_device_records_nothing_and_is_tried_again() -> R {
        for as_job in [false, true] {
            let (mut core, cards, _dir) = setup(&format!("unconfirmed-{as_job}"))?;
            let (mut checks, asked) = checks(Some(Ok(json!({}))), as_job);
            round(&mut checks, &mut core, &cards, 10)?;
            run_returns(&mut core, &cards)?;
            let before = core.events_after(0).len();
            checks.check = Box::new(Says(Some(Err("broken".to_owned())), as_job, asked.clone()));
            for (now, total) in [(20, 1), (49, 1), (50, 2), (79, 2), (80, 3)] {
                assert!(!round(&mut checks, &mut core, &cards, now)?, "at {now}");
                assert_eq!(asked.load(Ordering::SeqCst), total, "at {now}");
            }
            assert_eq!(core.events_after(0).len(), before);
            // The regular check keeps its cadence and still rejects.
            assert!(round(&mut checks, &mut core, &cards, 110)?);
            assert_eq!(rebuild_pool(&cards, core.events_after(0)).in_pool_ids(), ["local"]);
        }
        Ok(())
    }

    #[test]
    fn a_changed_card_is_recorded_once_and_the_device_stays() -> R {
        for as_job in [false, true] {
            let (mut core, cards, _dir) = setup(&format!("changed-{as_job}"))?;
            let before = core.events_after(0).len();
            let data = json!({"programs": {"claude": "2"}});
            let (mut checks, asked) = checks(Some(Ok(data.clone())), as_job);
            assert!(round(&mut checks, &mut core, &cards, 10)?);
            assert!(!round(&mut checks, &mut core, &cards, 110)?);
            assert_eq!(asked.load(Ordering::SeqCst), 2);
            let events = core.events_after(0).iter().skip(before).map(|r| r.event());
            let new: Vec<_> = events
                .map(|e| (e.kind.as_str(), e.device.as_deref(), e.data.clone()))
                .collect();
            let added = ("device_added", Some("a"), Some(data));
            assert_eq!(new, [added, ("device_confirmed", Some("a"), Some(json!({})))]);
            assert_eq!(rebuild_pool(&cards, core.events_after(0)).in_pool_ids(), ["a", "local"]);
        }
        Ok(())
    }

    #[test]
    fn a_changed_card_waits_while_a_return_is_not_yet_due() -> R {
        for as_job in [false, true] {
            let (mut core, cards, _dir) = setup(&format!("changed-returned-{as_job}"))?;
            run_returns(&mut core, &cards)?;
            let before = core.events_after(0).len();
            let (mut checks, asked) = checks(Some(Ok(json!({"card": 2}))), as_job);
            assert!(!round(&mut checks, &mut core, &cards, 10)?);
            assert_eq!(asked.load(Ordering::SeqCst), 1);
            assert_eq!(core.events_after(0).len(), before);
        }
        Ok(())
    }
}
