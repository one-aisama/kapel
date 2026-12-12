//! The memory of which device answered busy lately, so runs try the others first (R-072, R-067).

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Device name to the time until which it is remembered as busy.
#[derive(Debug, Default)]
pub(crate) struct BusySeen(BTreeMap<String, Instant>);

impl BusySeen {
    pub(crate) fn note(&mut self, device: &str, now: Instant, keep: Duration) {
        self.0.insert(device.to_owned(), now + keep);
    }

    pub(crate) fn recent(&self, device: &str, now: Instant) -> bool {
        self.0.get(device).is_some_and(|until| now < *until)
    }
}

pub(crate) fn seen() -> &'static Mutex<BusySeen> {
    static SEEN: OnceLock<Mutex<BusySeen>> = OnceLock::new();
    SEEN.get_or_init(Mutex::default)
}

/// Notes `device` as busy for `keep` seconds in the process-wide memory.
pub(crate) fn note_now(device: &str, keep_secs: u64) {
    let mut seen = seen().lock().unwrap_or_else(PoisonError::into_inner);
    seen.note(device, Instant::now(), Duration::from_secs(keep_secs));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_noted_device_is_recent_until_its_keep_time_and_not_after() {
        let (mut seen, start) = (BusySeen::default(), Instant::now());
        seen.note("a", start, Duration::from_secs(10));
        assert!(seen.recent("a", start + Duration::from_secs(9)));
        assert!(!seen.recent("a", start + Duration::from_secs(10)));
        assert!(!seen.recent("b", start));
    }
}
