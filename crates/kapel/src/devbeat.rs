//! Sign of life of the devices: probes them and feeds the pool heartbeats (R-062, R-063, R-137).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use kapel_device::card::DeviceId;
use kapel_device::pool::{Pool, PoolState};
use kapel_device::silent::heartbeat_withdrawn;
use kapel_device::ssh::SshTarget;
use kapel_device::sshrun::run;
use kapel_device::vanish::heartbeat;

use crate::devlist::DeviceList;
use crate::offturn::Pending;

/// The command of a sign of life; sh, cmd and PowerShell all run it.
const SIGN: &str = "echo kapel-alive";

/// The longest a sign of life may take.
const LIMIT: Duration = Duration::from_secs(30);

/// A probe that takes its time, to be run off the core's turn; true when the device answered.
pub type Probe = Box<dyn FnOnce() -> bool + Send>;

/// Tells whether a device answers.
pub trait Alive {
    fn alive(&mut self, device: &str) -> bool;

    /// The probe of `device` as a job (R-010); without one, `alive` is asked in place.
    fn job(&mut self, _device: &str) -> Option<Probe> {
        None
    }
}

/// Only the local device is alive.
pub struct LocalAlive;

impl Alive for LocalAlive {
    fn alive(&mut self, device: &str) -> bool {
        device == "local"
    }
}

/// Asks ssh devices for a sign of life; the key, the user and the address never leave the call.
pub struct SshAlive {
    pub devices: DeviceList,
}

impl Alive for SshAlive {
    fn alive(&mut self, device: &str) -> bool {
        self.devices.find(device).is_some_and(|known| answers(&known.target))
    }

    fn job(&mut self, device: &str) -> Option<Probe> {
        let target = self.devices.find(device)?.target;
        Some(Box::new(move || answers(&target)))
    }
}

/// Whether one cheap command ends with exit code 0 on the device of `target`.
fn answers(target: &SshTarget) -> bool {
    run(target, SIGN, b"", LIMIT).is_ok_and(|output| output.code == 0)
}

/// Remembers when each device was probed last, so a probe is not made more often than due.
#[derive(Default)]
pub struct Beater {
    last_probe: BTreeMap<String, u64>,
    pending: Pending<bool>,
    /// The devices whose first probe of this process is still running.
    unanswered: BTreeSet<String>,
    /// The devices whose last ended probe failed.
    silent: BTreeSet<String>,
}

impl Beater {
    /// Whether the last ended probe of `id` got no answer.
    pub fn silent(&self, id: &str) -> bool {
        self.silent.contains(id)
    }

    /// Records the sign of life of every ended probe that succeeded, then probes every pool device
    /// whose probe is due, whatever its state; a silent one is left alone. A device that is not
    /// vanished counts as alive until its first probe ends, so that a restart loses no device.
    pub fn tick(&mut self, pool: &mut Pool, alive: &mut dyn Alive, now: u64, interval_secs: u64) {
        for (id, answer) in self.pending.finished() {
            self.unanswered.remove(&id);
            if answer == Some(true) {
                self.silent.remove(&id);
                record(pool, &id, now);
            } else {
                self.silent.insert(id);
            }
        }
        let ids: Vec<String> = pool.all_ids().into_iter().map(String::from).collect();
        for id in ids {
            if crate::devlife::took(&id) {
                self.silent.remove(&id);
                record(pool, &id, now);
            }
            let due = self
                .last_probe
                .get(&id)
                .is_none_or(|last| now.saturating_sub(*last) >= interval_secs);
            let Ok(device) = DeviceId::new(id.as_str()) else {
                continue;
            };
            if due && !self.pending.is_running(&id) {
                let first = self.last_probe.insert(id.clone(), now).is_none();
                if let Some(job) = alive.job(&id) {
                    if self.pending.start(&id, job) && first {
                        self.unanswered.insert(id.clone());
                    }
                } else if alive.alive(&id) {
                    self.silent.remove(&id);
                    record(pool, &id, now);
                } else {
                    self.silent.insert(id.clone());
                }
            }
            if self.unanswered.contains(&id) && pool.state(&device) != Some(PoolState::Vanished) {
                record(pool, &id, now);
            }
        }
    }

    /// Counts every device whose probes did not fail as alive now, so that the sweep reaches only the silent ones.
    pub fn spare(&self, pool: &mut Pool, now: u64) {
        let ids: Vec<String> = pool.all_ids().into_iter().map(String::from).collect();
        for id in ids.iter().filter(|id| !self.silent(id)) {
            let vanished =
                DeviceId::new(id.as_str()).is_ok_and(|device| pool.state(&device) == Some(PoolState::Vanished));
            if !vanished {
                record(pool, id, now);
            }
        }
    }
}

/// A sign of life of the device, as the pool says it is now; an unknown one is left alone.
fn record(pool: &mut Pool, id: &str, now: u64) {
    let Ok(device) = DeviceId::new(id) else { return };
    let _unknown = match pool.state(&device) {
        Some(PoolState::Retired) => heartbeat_withdrawn(pool, &device, now),
        _ => heartbeat(pool, &device, now),
    };
}

/// One round without an interval: every device is probed; the answer of a job is not waited for.
pub fn beat(pool: &mut Pool, alive: &mut dyn Alive, now: u64) {
    Beater::default().tick(pool, alive, now, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_device::card::{Kind, parse_devices};
    use kapel_device::sshconfig::SshDevice;
    use kapel_device::vanish::sweep;
    use std::sync::mpsc;
    use std::time::Instant;

    struct Answers(Vec<&'static str>);

    impl Alive for Answers {
        fn alive(&mut self, device: &str) -> bool {
            self.0.contains(&device)
        }
    }

    fn pool_with(id: &str, state: PoolState) -> (Pool, DeviceId) {
        let text = format!(
            "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\n\
             env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
             [device.processor]\ncores = 2\nmodel = \"cpu-x\"\n[device.programs]\n"
        );
        let card = parse_devices(&text).unwrap().remove(0);
        let device = card.id.clone();
        let mut pool = Pool::new();
        pool.add(card, 1).unwrap();
        pool.restore(&device, PoolState::InPool, 1).unwrap();
        match state {
            PoolState::Retired => pool.retire(&device).unwrap(),
            other => pool.restore(&device, other, 1).unwrap(),
        }
        (pool, device)
    }

    /// Gives one job, which answers what the channel sends; counts the jobs asked for.
    struct Blocks(Option<mpsc::Receiver<bool>>, u32);

    impl Alive for Blocks {
        fn alive(&mut self, _device: &str) -> bool {
            false
        }

        fn job(&mut self, _device: &str) -> Option<Probe> {
            self.1 += 1;
            let wait = self.0.take()?;
            Some(Box::new(move || wait.recv().unwrap_or(false)))
        }
    }

    #[test]
    fn a_running_probe_blocks_no_tick_and_its_answer_is_recorded_later() {
        let (mut pool, id) = pool_with("a", PoolState::InPool);
        let (release, wait) = mpsc::channel();
        let mut alive = Blocks(Some(wait), 0);
        let mut beater = Beater::default();
        for now in [1000, 2000] {
            beater.tick(&mut pool, &mut alive, now, 10);
            assert!(sweep(&mut pool, now, 60).is_empty());
        }
        assert_eq!((alive.1, pool.last_seen(&id)), (1, Some(2000)));
        assert!(release.send(true).is_ok());
        let deadline = Instant::now() + Duration::from_secs(60);
        while beater.pending.is_running("a") && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(!beater.pending.is_running("a"), "the probe did not end in time");
        beater.tick(&mut pool, &mut alive, 3000, u64::MAX);
        assert_eq!((alive.1, pool.last_seen(&id)), (1, Some(3000)));
    }

    #[test]
    fn only_a_device_whose_probe_failed_is_swept() {
        let (mut pool, id) = pool_with("a", PoolState::InPool);
        let mut beater = Beater::default();
        beater.spare(&mut pool, 5000);
        assert!(sweep(&mut pool, 5000, 60).is_empty() && pool.last_seen(&id) == Some(5000));
        beater.tick(&mut pool, &mut Answers(vec![]), 5000, 10);
        beater.spare(&mut pool, 5100);
        assert_eq!(sweep(&mut pool, 5100, 60).len(), 1);
        assert_eq!(pool.state(&id), Some(PoolState::Vanished));
    }

    #[test]
    fn an_answering_probe_keeps_the_device_through_many_thresholds() {
        let (mut pool, id) = pool_with("a", PoolState::InPool);
        let mut beater = Beater::default();
        for now in (1000..10_000).step_by(30) {
            beater.tick(&mut pool, &mut Answers(vec!["a"]), now, 30);
            beater.spare(&mut pool, now);
            assert!(sweep(&mut pool, now, 120).is_empty(), "{now}");
        }
        assert_eq!(pool.state(&id), Some(PoolState::InPool));
    }

    #[test]
    fn a_run_on_the_device_is_a_sign_of_life_even_when_the_probe_failed() {
        let (mut pool, id) = pool_with("signed", PoolState::InPool);
        let mut beater = Beater::default();
        beater.tick(&mut pool, &mut Answers(vec![]), 100, 1000);
        assert!(beater.silent("signed"));
        crate::devlife::reached(&id);
        beater.tick(&mut pool, &mut Answers(vec![]), 200, 1000);
        assert!(!beater.silent("signed") && pool.last_seen(&id) == Some(200));
    }

    #[test]
    fn alive_device_gets_last_seen_now_and_silent_keeps_it() {
        let (mut pool, id) = pool_with("a", PoolState::InPool);
        beat(&mut pool, &mut Answers(vec![]), 50);
        assert_eq!(pool.last_seen(&id), Some(1));
        beat(&mut pool, &mut Answers(vec!["a"]), 60);
        assert_eq!(pool.last_seen(&id), Some(60));
    }

    #[test]
    fn vanished_device_that_answers_goes_to_checking() {
        let (mut pool, id) = pool_with("a", PoolState::InPool);
        let mut beater = Beater::default();
        beater.tick(&mut pool, &mut Answers(vec![]), 5, 10);
        pool.restore(&id, PoolState::Vanished, 1).unwrap();
        beater.tick(&mut pool, &mut Answers(vec!["a"]), 20, 10);
        assert_eq!(pool.state(&id), Some(PoolState::Checking));
    }

    #[test]
    fn retired_device_that_answers_stays_retired_with_new_last_seen() {
        let (mut pool, id) = pool_with("a", PoolState::Retired);
        beat(&mut pool, &mut Answers(vec!["a"]), 70);
        assert_eq!(pool.state(&id), Some(PoolState::Retired));
        assert_eq!(pool.last_seen(&id), Some(70));
    }

    #[test]
    fn probe_is_not_made_before_the_interval_passes() {
        let (mut pool, id) = pool_with("a", PoolState::InPool);
        let mut beater = Beater::default();
        beater.tick(&mut pool, &mut Answers(vec!["a"]), 100, 30);
        beater.tick(&mut pool, &mut Answers(vec!["a"]), 120, 30);
        assert_eq!(pool.last_seen(&id), Some(100));
        beater.tick(&mut pool, &mut Answers(vec!["a"]), 130, 30);
        assert_eq!(pool.last_seen(&id), Some(130));
    }

    #[test]
    fn checking_device_that_answers_gets_last_seen() {
        let (mut pool, id) = pool_with("a", PoolState::Checking);
        beat(&mut pool, &mut Answers(vec!["a"]), 40);
        assert_eq!(pool.last_seen(&id), Some(40));
    }

    #[test]
    fn fresh_beater_moves_vanished_device_to_checking() {
        let (mut pool, id) = pool_with("a", PoolState::Vanished);
        Beater::default().tick(&mut pool, &mut Answers(vec!["a"]), 20, 10);
        assert_eq!(pool.state(&id), Some(PoolState::Checking));
    }

    #[test]
    fn newly_added_device_is_probed() {
        let (mut pool, _) = pool_with("a", PoolState::InPool);
        let (other, _) = pool_with("b", PoolState::InPool);
        let card = other.card(&DeviceId::new("b").unwrap()).cloned().unwrap();
        pool.add(card, 3).unwrap();
        let mut asked = Answers(vec!["b"]);
        beat(&mut pool, &mut asked, 90);
        assert_eq!(pool.last_seen(&DeviceId::new("b").unwrap()), Some(90));
    }

    #[test]
    fn a_device_pushed_to_a_clone_of_the_list_is_found_by_the_sign_of_life() -> Result<(), String> {
        let list = DeviceList::default();
        let mut ssh = SshAlive { devices: list.clone() };
        assert!(ssh.job("late").is_none());
        let target = SshTarget::new("user", "host", std::env::temp_dir().join("test-key"), None)
            .map_err(|e| format!("{e:?}"))?;
        list.push(SshDevice {
            id: DeviceId::new("late").map_err(|e| format!("{e:?}"))?,
            target,
            root: "/one".into(),
            projects: Vec::new(),
            env_version: "1".into(),
            kind: Kind::Own,
            limiter: Vec::new(),
            busy_code: 78,
        });
        assert!(ssh.job("late").is_some());
        Ok(())
    }
}
