//! Why a queued run waits: all fitting devices are busy, or there is no device for it (R-137).

use crate::fit::NoFit;

/// The reason a queued run waits. The reasons are a closed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitReason {
    Busy,
    NoDevice,
}

impl WaitReason {
    pub fn label(self) -> &'static str {
        match self {
            WaitReason::Busy => "busy",
            WaitReason::NoDevice => "no device",
        }
    }
}

/// R-137: turns the reason why no device fits into the reason why the run waits.
pub fn wait_reason(why: NoFit) -> WaitReason {
    match why {
        NoFit::NotEnoughFreeMemory | NoFit::NotEnoughFreeCores => WaitReason::Busy,
        NoFit::NoDeviceWithOs | NoFit::NoDeviceWithProgram | NoFit::NotAdmitted | NoFit::NoneInPool => {
            WaitReason::NoDevice
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{DeviceId, parse_devices};
    use crate::confirm::Verdict;
    use crate::fit::{Load, Need, fit};
    use crate::pool::Pool;
    use std::collections::BTreeMap;

    fn id(name: &str) -> DeviceId {
        DeviceId::new(name).unwrap()
    }

    fn pooled(pool: &mut Pool, name: &str, project: &str) {
        let text = format!(
            "[[device]]\nid = \"{name}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\n\
             env_version = \"0.1\"\nprojects = [\"{project}\"]\nkind = \"own\"\n\
             [device.processor]\ncores = 2\nmodel = \"cpu-x\"\n[device.programs]\n"
        );
        pool.add(parse_devices(&text).unwrap().remove(0), 1).unwrap();
        pool.apply_check(&id(name), Verdict::Confirmed).unwrap();
    }

    fn two_devices() -> Pool {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-a", "p");
        pooled(&mut pool, "dev-b", "p");
        pool
    }

    fn need() -> Need {
        Need {
            project: "p".to_string(),
            os: None,
            programs: Vec::new(),
            memory_mib: 100,
            cores: 1,
        }
    }

    #[test]
    fn withdrawn_devices_leave_the_others_and_then_no_device() {
        let mut pool = two_devices();
        pool.retire(&id("dev-a")).unwrap();
        assert_eq!(fit(&pool, &BTreeMap::new(), &need()), Ok(vec![id("dev-b")]));
        pool.retire(&id("dev-b")).unwrap();
        let why = fit(&pool, &BTreeMap::new(), &need()).unwrap_err();
        assert_eq!(wait_reason(why), WaitReason::NoDevice);
        assert_eq!(wait_reason(why).label(), "no device");
    }

    #[test]
    fn device_that_does_not_admit_the_project_gives_no_device() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-a", "p");
        pooled(&mut pool, "dev-b", "q");
        pool.retire(&id("dev-a")).unwrap();
        let why = fit(&pool, &BTreeMap::new(), &need()).unwrap_err();
        assert_eq!(wait_reason(why), WaitReason::NoDevice);
    }

    #[test]
    fn full_device_gives_busy() {
        let mut pool = two_devices();
        pool.retire(&id("dev-a")).unwrap();
        let full = Load {
            used_memory_mib: 1024,
            busy_cores: 2,
            sessions: 1,
        };
        let loads = BTreeMap::from([("dev-b".to_string(), full)]);
        let why = fit(&pool, &loads, &need()).unwrap_err();
        assert_eq!(wait_reason(why), WaitReason::Busy);
        assert_eq!(wait_reason(why).label(), "busy");
    }

    #[test]
    fn device_without_free_cores_gives_busy() {
        let mut pool = Pool::new();
        pooled(&mut pool, "dev-a", "p");
        let no_cores = Load {
            used_memory_mib: 0,
            busy_cores: 2,
            sessions: 1,
        };
        let loads = BTreeMap::from([("dev-a".to_string(), no_cores)]);
        let why = fit(&pool, &loads, &need()).unwrap_err();
        assert_eq!(why, NoFit::NotEnoughFreeCores);
        assert_eq!(wait_reason(why), WaitReason::Busy);
    }
}
