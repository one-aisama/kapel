//! The memory of which device answered busy lately, so runs try the others first (R-072, R-067).

use std::collections::BTreeMap;
#[cfg(not(test))]
use std::sync::OnceLock;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use kapel_journal::Recorded;
use kapel_metrics::settings::Settings;
use kapel_wire::settingslog::settings_from_events;

/// Device name to the time until which it is remembered as busy.
#[derive(Debug, Default)]
pub(crate) struct BusySeen(BTreeMap<String, Instant>);

impl BusySeen {
    pub(crate) fn note(&mut self, device: &str, now: Instant, keep: Duration) {
        let until = now
            .checked_add(keep)
            .unwrap_or_else(|| now + Duration::from_secs(86_400 * 365));
        self.0.insert(device.to_owned(), until);
    }

    pub(crate) fn recent(&self, device: &str, now: Instant) -> bool {
        self.0.get(device).is_some_and(|until| now < *until)
    }
}

#[cfg(not(test))]
pub(crate) fn seen() -> &'static Mutex<BusySeen> {
    static SEEN: OnceLock<Mutex<BusySeen>> = OnceLock::new();
    SEEN.get_or_init(Mutex::default)
}

// Each test thread has its own memory, so tests that note a device do not disturb one another.
#[cfg(test)]
pub(crate) fn seen() -> &'static Mutex<BusySeen> {
    thread_local!(static SEEN: &'static Mutex<BusySeen> = Box::leak(Box::default()));
    SEEN.with(|seen| *seen)
}

/// Notes `device` as busy for `keep_secs` seconds in the process-wide memory.
pub(crate) fn note_now(device: &str, keep_secs: u64) {
    let mut seen = seen().lock().unwrap_or_else(PoisonError::into_inner);
    seen.note(device, Instant::now(), Duration::from_secs(keep_secs));
}

/// The effective value of the setting `name` of `project`, the built-in default without a journal value.
pub(crate) fn setting(events: &[Recorded], project: &str, name: &str) -> u64 {
    let own = settings_from_events(events, project)
        .ok()
        .and_then(|settings| settings.get(name));
    own.or_else(|| Settings::default_of(name)).unwrap_or_default()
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

    #[test]
    fn a_huge_keep_time_does_not_overflow_and_stays_recent() {
        let (mut seen, start) = (BusySeen::default(), Instant::now());
        seen.note("a", start, Duration::from_secs(u64::MAX));
        assert!(seen.recent("a", start + Duration::from_secs(3600)));
    }
}
