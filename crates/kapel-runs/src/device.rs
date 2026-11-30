//! Matching a run to a device that has everything it needs (R-067, R-068).

use std::collections::BTreeSet;

use crate::run::{Os, Requirements};

/// Plain-data view of a device; the real device card belongs to a later crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceView {
    pub name: String,
    pub os: Os,
    pub programs: BTreeSet<String>,
    pub total_memory_mb: u64,
    pub free_memory_mb: u64,
    pub free_cpu_percent: u8,
}

/// How a device stands against a run's requirements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Fits,
    /// Has everything, but not enough free memory or processor right now.
    Busy,
    /// Never can satisfy the requirements.
    Lacks,
}

/// Where a run can go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    On(usize),
    WaitBusy,
    NoSuitableDevice { need: Requirements },
}

pub fn fit(req: &Requirements, device: &DeviceView, min_free_cpu_percent: u8) -> Fit {
    let wrong_os = req.os.is_some_and(|os| os != device.os);
    let wrong_name = req.device.as_ref().is_some_and(|n| *n != device.name);
    let missing = req.programs.iter().any(|p| !device.programs.contains(p));
    if wrong_os || wrong_name || missing || device.total_memory_mb < req.min_memory_mb {
        Fit::Lacks
    } else if device.free_memory_mb < req.min_memory_mb || device.free_cpu_percent < min_free_cpu_percent {
        Fit::Busy
    } else {
        Fit::Fits
    }
}

/// Picks the first fitting device by name order, skipping `exclude`d names (which still make it wait).
pub fn place(req: &Requirements, devices: &[DeviceView], min_free_cpu_percent: u8, exclude: &[String]) -> Placement {
    let mut order: Vec<usize> = (0..devices.len()).collect();
    order.sort_by(|&a, &b| devices[a].name.cmp(&devices[b].name));
    let mut busy = false;
    for i in order {
        let f = fit(req, &devices[i], min_free_cpu_percent);
        if exclude.contains(&devices[i].name) {
            // A lost device may come back, so a run that only fits there waits.
            busy |= f != Fit::Lacks;
        } else if f == Fit::Fits {
            return Placement::On(i);
        } else {
            busy |= f == Fit::Busy;
        }
    }
    if busy {
        Placement::WaitBusy
    } else {
        Placement::NoSuitableDevice { need: req.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(name: &str, os: Os, free_mem: u64) -> DeviceView {
        DeviceView {
            name: name.into(),
            os,
            programs: ["git".to_owned()].into(),
            total_memory_mb: 8000,
            free_memory_mb: free_mem,
            free_cpu_percent: 80,
        }
    }

    fn req(os: Option<Os>) -> Requirements {
        Requirements {
            os,
            ..Requirements::default()
        }
    }

    #[test]
    fn windows_run_waits_for_a_windows_device() {
        let r = req(Some(Os::Windows));
        let mut pool = vec![dev("a", Os::Linux, 4000)];
        assert_eq!(
            place(&r, &pool, 10, &[]),
            Placement::NoSuitableDevice { need: r.clone() }
        );
        assert_eq!(place(&r, &[], 10, &[]), Placement::NoSuitableDevice { need: r.clone() });
        pool.push(dev("w", Os::Windows, 4000));
        assert_eq!(place(&r, &pool, 10, &[]), Placement::On(1));
    }

    #[test]
    fn missing_program_lacks_and_full_memory_is_busy() {
        let d = dev("a", Os::Linux, 100);
        let need_cargo = Requirements {
            programs: vec!["cargo".into()],
            ..Requirements::default()
        };
        assert_eq!(fit(&need_cargo, &d, 10), Fit::Lacks);
        let need_mem = Requirements {
            min_memory_mb: 2000,
            ..Requirements::default()
        };
        assert_eq!(fit(&need_mem, &d, 10), Fit::Busy);
        assert_eq!(place(&need_mem, std::slice::from_ref(&d), 10, &[]), Placement::WaitBusy);
        let too_big = Requirements {
            min_memory_mb: 9000,
            ..Requirements::default()
        };
        assert_eq!(fit(&too_big, &d, 10), Fit::Lacks);
        assert_eq!(fit(&Requirements::default(), &d, 90), Fit::Busy);
    }

    #[test]
    fn named_device_is_honored_ties_by_name_and_exclude_skips() {
        let pool = [dev("b", Os::Linux, 4000), dev("a", Os::Linux, 4000)];
        let named = Requirements {
            device: Some("b".into()),
            ..Requirements::default()
        };
        assert_eq!(fit(&named, &pool[1], 10), Fit::Lacks);
        assert_eq!(place(&named, &pool, 10, &[]), Placement::On(0));
        assert_eq!(place(&req(None), &pool, 10, &[]), Placement::On(1));
        assert_eq!(place(&req(None), &pool, 10, &["a".to_owned()]), Placement::On(0));
    }

    #[test]
    fn an_excluded_device_that_is_busy_gives_wait_busy() {
        let pool = [dev("a", Os::Linux, 100)];
        let need = Requirements {
            min_memory_mb: 2000,
            ..Requirements::default()
        };
        assert_eq!(place(&need, &pool, 10, &["a".to_owned()]), Placement::WaitBusy);
    }

    #[test]
    fn the_only_fitting_device_being_excluded_waits_instead_of_no_suitable() {
        let pool = [dev("a", Os::Linux, 4000)];
        assert_eq!(place(&req(None), &pool, 10, &["a".to_owned()]), Placement::WaitBusy);
        let windows = req(Some(Os::Windows));
        assert_eq!(
            place(&windows, &pool, 10, &["a".to_owned()]),
            Placement::NoSuitableDevice { need: windows.clone() }
        );
    }
}
