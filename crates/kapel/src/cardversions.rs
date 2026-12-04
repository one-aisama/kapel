//! The Claude Code versions of the device cards, shared and following the journal (R-005, R-083).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kapel_device::DeviceCard;
use kapel_journal::Recorded;

use crate::devcard::cards_from_events;

#[derive(Default)]
struct Known {
    /// Device id -> the Claude Code version its card records.
    versions: BTreeMap<String, String>,
    /// The number of the last journal event seen.
    seen: u64,
}

impl Known {
    fn take(&mut self, card: &DeviceCard) {
        let device = card.id.as_str().to_string();
        match card.programs.get("claude") {
            Some(version) => self.versions.insert(device, version.clone()),
            None => self.versions.remove(&device),
        };
    }
}

/// A cheap clone; all clones share the versions.
#[derive(Clone, Default)]
pub struct CardVersions(Arc<Mutex<Known>>);

impl CardVersions {
    pub fn new(cards: &[DeviceCard]) -> CardVersions {
        let versions = CardVersions::default();
        let mut known = versions.known();
        cards.iter().for_each(|card| known.take(card));
        drop(known);
        versions
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The Claude Code version the card of `device` records.
    pub fn get(&self, device: &str) -> Option<String> {
        self.known().versions.get(device).cloned()
    }

    /// Takes in the cards of the events after the last one seen; `events` is in journal order.
    pub fn follow(&self, events: &[Recorded], project: &str) {
        let mut known = self.known();
        let start = events.partition_point(|rec| rec.event().seq <= known.seen);
        let fresh = events.get(start..).unwrap_or_default();
        let Some(last) = fresh.last() else {
            return;
        };
        known.seen = last.event().seq;
        for card in cards_from_events(fresh, project) {
            known.take(&card);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::tests::{Dir, harness};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_device::DeviceId;
    use kapel_wire::device::device_event;
    use serde_json::{Value, json};

    fn add(core: &mut Core, device: &str, programs: Value) -> Result<(), Box<dyn std::error::Error>> {
        let id = DeviceId::new(device).map_err(|e| format!("{e:?}"))?;
        let data = json!({"os": "linux", "os_version": "6", "memory_mib": 4096, "cores": 8, "cpu_model": "m",
            "programs": programs, "env_version": "3", "projects": ["demo"], "kind": "own"});
        core.record(device_event("device_added", &id, data))?;
        Ok(())
    }

    #[test]
    fn a_later_card_changes_the_version_of_its_device_only() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-cardversions", "follow")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        add(&mut core, "dev-a", json!({"claude": "2.1.1"}))?;
        add(&mut core, "dev-b", json!({"claude": "2.1.2"}))?;
        let harness = harness(&Dir(dir.join("harness")), "claude")?.with_device_cards(&[]);
        let versions = harness.card_versions();
        let version_of = |device| harness.pin_on(device).and_then(|pin| pin.version);
        versions.follow(core.events_after(0), "demo");
        assert_eq!(version_of("dev-a").as_deref(), Some("2.1.1"));
        add(&mut core, "dev-a", json!({"claude": "2.1.3"}))?;
        versions.follow(core.events_after(0), "demo");
        assert_eq!(version_of("dev-a").as_deref(), Some("2.1.3"));
        assert_eq!(versions.get("dev-b").as_deref(), Some("2.1.2"));
        add(&mut core, "dev-a", json!({}))?;
        versions.follow(core.events_after(0), "demo");
        assert_eq!((version_of("dev-a"), versions.get("dev-b").is_some()), (None, true));
        Ok(())
    }
}
