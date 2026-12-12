//! Signs of life that ssh runs on a device leave for the desk (R-063, R-137).

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

use kapel_device::DeviceId;
use kapel_device::sshrun::SshOutput;

/// The exit code of ssh itself when the connection fails.
const CONNECTION_LOST: i32 = 255;

static SEEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn seen() -> MutexGuard<'static, BTreeSet<String>> {
    SEEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Passes `result` on; a run that reached the device is a sign of life of `device`.
pub fn noted<E>(device: &DeviceId, result: Result<SshOutput, E>) -> Result<SshOutput, E> {
    if result.as_ref().is_ok_and(|done| done.code != CONNECTION_LOST) {
        reached(device);
    }
    result
}

/// A sign of life of `device`.
pub fn reached(device: &DeviceId) {
    seen().insert(device.as_str().to_owned());
}

/// Whether `device` gave a sign of life since the last call for it.
pub fn took(device: &str) -> bool {
    seen().remove(device)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(code: i32) -> SshOutput {
        SshOutput {
            code,
            stdout: Vec::new(),
            stderr: String::new(),
        }
    }

    #[test]
    fn a_run_that_reached_the_device_is_a_sign_of_life_and_a_lost_connection_is_not() -> Result<(), String> {
        let (reached, lost) = (
            DeviceId::new("life-reached").map_err(|e| format!("{e:?}"))?,
            DeviceId::new("life-lost").map_err(|e| format!("{e:?}"))?,
        );
        assert!(noted::<()>(&reached, Ok(output(1))).is_ok());
        assert!(noted::<()>(&lost, Ok(output(CONNECTION_LOST))).is_ok());
        assert!(noted(&lost, Err::<SshOutput, _>("down")).is_err());
        assert!(took("life-reached") && !took("life-lost"));
        assert!(!took("life-reached"));
        Ok(())
    }
}
