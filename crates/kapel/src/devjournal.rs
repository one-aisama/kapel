//! The outcome of the local device check in the journal, with the full card (R-061, R-062, R-099).

use kapel_core::core::{Core, CoreError};
use kapel_device::{DeviceCard, Kind, Verdict};
use kapel_wire::device::device_event;
use serde_json::{Value, json};

/// Records what the check of the local device said about its card; what the journal already says is not repeated.
pub fn record_local_check(core: &mut Core, card: &DeviceCard, verdict: &Verdict) -> Result<(), CoreError> {
    let data = card_data(card);
    let added = latest(core, card, &["device_added"]).is_none_or(|(_, old)| old.as_ref() != Some(&data));
    if added {
        core.record(device_event("device_added", &card.id, data))?;
    }
    let last = latest(core, card, &["device_confirmed", "device_rejected"]);
    let (kind, data) = match verdict {
        Verdict::Confirmed => ("device_confirmed", json!({})),
        Verdict::Rejected(found) => {
            let reasons: Vec<String> = found.iter().map(|m| m.journal_reason()).collect();
            ("device_rejected", json!({ "reason": reasons.join(",") }))
        }
    };
    // A new card needs its own outcome; a repeated confirmation counts whatever its data.
    let known =
        last.is_some_and(|(was, old)| was == kind && (kind == "device_confirmed" || old.as_ref() == Some(&data)));
    if added || !known {
        core.record(device_event(kind, &card.id, data))?;
    }
    Ok(())
}

/// The data of the `device_added` event that describes the card.
pub(crate) fn card_data(card: &DeviceCard) -> Value {
    json!({
        "os": format!("{:?}", card.os).to_lowercase(),
        "os_version": card.os_version,
        "memory_mib": card.memory_mib,
        "cores": card.processor.cores,
        "cpu_model": card.processor.model,
        "programs": card.programs,
        "env_version": card.env_version,
        "projects": card.projects,
        "kind": if card.kind == Kind::Cloud { "cloud" } else { "own" },
    })
}

/// The kind and data of the latest event of the card's device that has one of the kinds.
fn latest(core: &Core, card: &DeviceCard, kinds: &[&str]) -> Option<(String, Option<Value>)> {
    let mut events = core.events_after(0).iter().map(|r| r.event());
    let found = events.rfind(|e| e.device.as_deref() == Some(card.id.as_str()) && kinds.contains(&e.kind.as_str()));
    found.map(|e| (e.kind.clone(), e.data.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devpool::DevicePool;
    use kapel_device::confirm::Mismatch;
    use kapel_device::{DeviceId, Os, Processor};
    use std::collections::BTreeMap;

    /// A temp folder, removed on drop, also when an assert fails.
    struct Folder(std::path::PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_confirmation_is_recorded_once_and_a_rejection_takes_local_out() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-devjournal-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let folder = Folder(dir);
        let mut core = Core::open(&folder.0.join("journal.jsonl"))?;
        let card = DeviceCard {
            id: DeviceId::new("local").map_err(|e| e.to_string())?,
            os: Os::Linux,
            os_version: "6.1".to_string(),
            memory_mib: 8000,
            processor: Processor {
                cores: 4,
                model: "cpu-x".to_string(),
            },
            programs: BTreeMap::from([("git".to_string(), "2.50".to_string())]),
            env_version: "0.1".to_string(),
            projects: vec!["proj".to_string()],
            kind: Kind::Own,
        };
        let kinds = |core: &Core| -> Vec<String> {
            let events = core.events_after(0).iter().map(|r| r.event());
            let ours = events.filter(|e| e.device.is_some());
            ours.map(|e| e.kind.clone()).collect()
        };
        record_local_check(&mut core, &card, &Verdict::Confirmed)?;
        record_local_check(&mut core, &card, &Verdict::Confirmed)?;
        assert_eq!(kinds(&core), ["device_added", "device_confirmed"]);
        let views = DevicePool::rebuild(core.events_after(0), "proj").views(&BTreeMap::new());
        let held: Vec<_> = views.iter().map(|v| (v.name.as_str(), v.total_memory_mb)).collect();
        assert_eq!(held, [("local", 8000)]);
        let rejected = Verdict::Rejected(vec![Mismatch::MemoryOverstated, Mismatch::ClaudeMissing]);
        record_local_check(&mut core, &card, &rejected)?;
        record_local_check(&mut core, &card, &rejected)?;
        assert_eq!(kinds(&core), ["device_added", "device_confirmed", "device_rejected"]);
        let views = DevicePool::rebuild(core.events_after(0), "proj").views(&BTreeMap::new());
        assert!(views.is_empty());
        let reason = latest(&core, &card, &["device_rejected"]).and_then(|(_, data)| data);
        assert_eq!(reason, Some(json!({"reason": "memory_overstated,claude_missing"})));
        Ok(())
    }
}
