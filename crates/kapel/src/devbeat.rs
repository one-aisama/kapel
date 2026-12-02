//! Sign of life of the devices: probes them and feeds the pool heartbeats (R-062, R-063, R-137).

use std::collections::BTreeMap;
use std::time::Duration;

use kapel_device::card::DeviceId;
use kapel_device::pool::{Pool, PoolState};
use kapel_device::silent::heartbeat_withdrawn;
use kapel_device::sshconfig::SshDevice;
use kapel_device::sshprobe::probe_over_ssh;
use kapel_device::vanish::heartbeat;

/// The longest one probe step may take.
const STEP: Duration = Duration::from_secs(60);

/// Tells whether a device answers.
pub trait Alive {
    fn alive(&mut self, device: &str) -> bool;
}

/// Only the local device is alive.
pub struct LocalAlive;

impl Alive for LocalAlive {
    fn alive(&mut self, device: &str) -> bool {
        device == "local"
    }
}

/// Probes ssh devices; the key, the user and the address never leave this function.
pub struct SshAlive {
    pub devices: Vec<SshDevice>,
}

impl Alive for SshAlive {
    fn alive(&mut self, device: &str) -> bool {
        let found = self.devices.iter().find(|known| known.id.as_str() == device);
        found.is_some_and(|known| probe_over_ssh(&known.target, STEP).is_ok())
    }
}

/// Remembers when each device was probed last, so a probe is not made more often than due.
#[derive(Default)]
pub struct Beater {
    last_probe: BTreeMap<String, u64>,
}

impl Beater {
    /// Probes every pool device whose probe is due, whatever its state, and records its sign of
    /// life; a silent one is left alone.
    pub fn tick(&mut self, pool: &mut Pool, alive: &mut dyn Alive, now: u64, interval_secs: u64) {
        let ids: Vec<String> = pool.all_ids().into_iter().map(String::from).collect();
        for id in ids {
            let due = self
                .last_probe
                .get(&id)
                .is_none_or(|last| now.saturating_sub(*last) >= interval_secs);
            let Ok(device) = DeviceId::new(id.as_str()) else {
                continue;
            };
            let Some(state) = pool.state(&device) else { continue };
            if !due {
                continue;
            }
            self.last_probe.insert(id.clone(), now);
            if !alive.alive(&id) {
                continue;
            }
            let _ = match state {
                PoolState::Retired => heartbeat_withdrawn(pool, &device, now),
                _ => heartbeat(pool, &device, now),
            };
        }
    }
}

/// One round without an interval: every device is probed.
pub fn beat(pool: &mut Pool, alive: &mut dyn Alive, now: u64) {
    Beater::default().tick(pool, alive, now, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_device::card::parse_devices;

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
}
