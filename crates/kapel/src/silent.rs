//! Breaks off the working sessions that went silent past the threshold of their project (R-101).

use std::time::{SystemTime, UNIX_EPOCH};

use kapel_core::core::Core;
use kapel_wire::silence::{record_broke_off, silent};

use crate::host::Host;

/// The time of this machine in milliseconds since the Unix epoch, as the journal counts it.
pub(crate) fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Records that each silent session of the project broke off and closes it; its Closed event then drops
/// the session and returns its unit. A session whose record fails stays open and is found again.
pub(crate) fn sweep(core: &mut Core, project: &str, host: &Host, now_ms: u64) {
    let found = match silent(core.events_after(0), project, now_ms) {
        Ok(found) => found,
        Err(error) => return eprintln!("kapel serve: the silent sessions are not read: {error:?}"),
    };
    for entry in found {
        match record_broke_off(core, project, &entry) {
            Ok(_) => host.close(&entry.session),
            Err(error) => eprintln!("kapel serve: the broke-off session is not recorded: {error}"),
        }
    }
}
