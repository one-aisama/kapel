//! Load of the devices: measured by the serve program itself on the cadence of the settings (R-067, R-072).

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use kapel_device::{DeviceCard, DeviceId, Load, Os, Pool, SshDevice, linux_script, load_command, read_load, sshrun};

/// The longest one load command over ssh may take.
const LIMIT: Duration = Duration::from_secs(60);

/// Measures the load of one device; `None` when it could not be measured.
pub trait Meter {
    fn measure(&mut self, card: &DeviceCard) -> Option<Load>;
}

/// Measures this machine and the ssh devices; no error leaves it, so none carries the key, user or
/// address.
pub struct Meters {
    pub devices: Vec<SshDevice>,
}

impl Meter for Meters {
    fn measure(&mut self, card: &DeviceCard) -> Option<Load> {
        let output = if card.id.as_str() == "local" {
            let command = load_command(Os::Linux).filter(|_| cfg!(target_os = "linux"))?;
            let output = Command::new("sh").args(["-c", command]).output().ok()?;
            output.status.success().then_some(output.stdout)?
        } else {
            let device = self.devices.iter().find(|known| known.id == card.id)?;
            let command = load_command(card.os)?;
            let line = match card.os {
                Os::Linux => linux_script(command),
                Os::Windows | Os::Macos => command.to_string(),
            };
            let output = sshrun::run(&device.target, &line, b"", LIMIT).ok()?;
            (output.code == 0).then_some(output.stdout)?
        };
        read_load(card.os, &String::from_utf8_lossy(&output), card.processor.cores)
    }
}

/// The loads that were really measured, shared with whoever shows them: device id -> load.
#[derive(Clone, Default)]
pub struct MeasuredLoads(Arc<Mutex<BTreeMap<String, Load>>>);

impl MeasuredLoads {
    fn loads(&self) -> MutexGuard<'_, BTreeMap<String, Load>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replaces the loads with the latest ones.
    pub fn publish(&self, loads: BTreeMap<String, Load>) {
        *self.loads() = loads;
    }

    /// A copy of the latest loads.
    pub fn snapshot(&self) -> BTreeMap<String, Load> {
        self.loads().clone()
    }
}

/// Remembers when each device was measured last and whether that measurement succeeded.
#[derive(Default)]
pub struct LoadBeat {
    last_measure: BTreeMap<String, u64>,
    good: BTreeSet<String>,
}

impl LoadBeat {
    /// Whether the last measurement of the device succeeded.
    pub fn is_good(&self, id: &str) -> bool {
        self.good.contains(id)
    }

    /// Measures every in-pool device whose measurement is due. A failed one counts as fully loaded:
    /// a device whose free memory and processor are unknown takes no new run (R-067).
    pub fn tick(
        &mut self,
        pool: &Pool,
        meter: &mut dyn Meter,
        loads: &mut BTreeMap<String, Load>,
        now: u64,
        interval_secs: u64,
    ) {
        for id in pool.in_pool_ids() {
            let due = self
                .last_measure
                .get(id)
                .is_none_or(|last| now.saturating_sub(*last) >= interval_secs);
            if !due {
                continue;
            }
            let Some(card) = DeviceId::new(id).ok().and_then(|device| pool.card(&device)) else {
                continue;
            };
            self.last_measure.insert(id.to_string(), now);
            let measured = meter.measure(card);
            if measured.is_some() {
                self.good.insert(id.to_string());
            } else {
                self.good.remove(id);
            }
            let load = measured.unwrap_or(Load {
                used_memory_mib: card.memory_mib,
                busy_cores: card.processor.cores,
                sessions: 0,
            });
            loads.insert(id.to_string(), load);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_device::{PoolState, parse_devices};

    /// Gives its answer and records who was asked.
    struct StandIn(Option<Load>, Vec<String>);

    impl Meter for StandIn {
        fn measure(&mut self, card: &DeviceCard) -> Option<Load> {
            self.1.push(card.id.as_str().to_string());
            self.0
        }
    }

    fn card(id: &str) -> DeviceCard {
        let text = format!(
            "[[device]]\nid = \"{id}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\n\
             env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
             [device.processor]\ncores = 2\nmodel = \"cpu-x\"\n[device.programs]\n"
        );
        parse_devices(&text).unwrap().remove(0)
    }

    fn load(used_memory_mib: u64, busy_cores: u32) -> Load {
        Load {
            used_memory_mib,
            busy_cores,
            sessions: 0,
        }
    }

    /// A pool with the device "a" in it.
    fn pool() -> Pool {
        let mut pool = Pool::new();
        pool.add(card("a"), 1).unwrap();
        pool.restore(&card("a").id, PoolState::InPool, 1).unwrap();
        pool
    }

    #[test]
    fn a_device_is_measured_only_when_due() {
        let (pool, mut beat, mut loads) = (pool(), LoadBeat::default(), BTreeMap::new());
        let mut meter = StandIn(Some(load(100, 1)), Vec::new());
        beat.tick(&pool, &mut meter, &mut loads, 100, 30);
        assert_eq!(loads.get("a"), Some(&load(100, 1)));
        meter.0 = Some(load(200, 2));
        beat.tick(&pool, &mut meter, &mut loads, 129, 30);
        assert_eq!(meter.1, ["a"]);
        assert_eq!(loads.get("a"), Some(&load(100, 1)));
        beat.tick(&pool, &mut meter, &mut loads, 130, 30);
        assert_eq!(meter.1, ["a", "a"]);
        assert_eq!(loads.get("a"), Some(&load(200, 2)));
    }

    #[test]
    fn a_failed_measurement_is_a_full_load_until_a_good_one() {
        let (pool, mut beat, mut loads) = (pool(), LoadBeat::default(), BTreeMap::new());
        let mut meter = StandIn(None, Vec::new());
        beat.tick(&pool, &mut meter, &mut loads, 100, 30);
        assert_eq!(loads.get("a"), Some(&load(1024, 2)));
        meter.0 = Some(load(100, 1));
        beat.tick(&pool, &mut meter, &mut loads, 130, 30);
        assert_eq!(loads.get("a"), Some(&load(100, 1)));
    }

    #[test]
    fn a_device_not_in_the_pool_is_not_asked() {
        let mut pool = pool();
        pool.add(card("b"), 1).unwrap();
        let mut loads = BTreeMap::new();
        let mut meter = StandIn(None, Vec::new());
        LoadBeat::default().tick(&pool, &mut meter, &mut loads, 100, 30);
        assert_eq!(meter.1, ["a"]);
        assert!(!loads.contains_key("b"));
    }

    #[cfg(unix)]
    #[test]
    fn an_ssh_device_is_measured_through_the_stand_in() {
        let script = r#"case "$*" in *"cat /proc/meminfo /proc/loadavg"*) ;; *) exit 1;; esac
            printf 'MemTotal: 16384000 kB\nMemAvailable: 12288000 kB\n1.60 1.10 0.90 3/467 12345\n'"#;
        let fixture = crate::remoteclone::tests::Fixture::new("load", script);
        let mut meters = Meters {
            devices: vec![fixture.remote().device],
        };
        assert_eq!(meters.measure(&card("dev-a")), Some(load(4000, 2)));
        assert_eq!(meters.measure(&card("dev-z")), None);
    }
}
