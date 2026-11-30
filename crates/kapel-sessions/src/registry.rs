//! Session registry folded from journal events: creation and listing, state survives a restart (R-003, R-004).

use crate::record::SessionRecord;
use crate::state::SessionState;
use crate::stream::NewEvent;
use kapel_journal::{Recorded, Who};
use kapel_model::EnvValue;
use serde_json::Value;
use std::collections::BTreeMap;

/// A session as the registry knows it.
/// `state` is None until a later unit folds state events; this unit always leaves it None.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub record: SessionRecord,
    pub state: Option<SessionState>,
}

/// All sessions of the journal, keyed by session number.
#[derive(Debug, Default)]
pub struct Registry {
    entries: BTreeMap<String, Entry>,
}

impl Registry {
    /// Fold the journal in order; only `session_created` events with a valid record count.
    pub fn from_events(events: &[Recorded]) -> Self {
        let mut entries = BTreeMap::new();
        for recorded in events {
            let event = recorded.event();
            if event.kind != "session_created" {
                continue;
            }
            let Some(data) = event.data.clone() else {
                continue;
            };
            let Ok(record) = serde_json::from_value::<SessionRecord>(data) else {
                continue;
            };
            let number = record.number.clone();
            entries.entry(number).or_insert(Entry { record, state: None });
        }
        Self { entries }
    }

    /// The session with this exact number.
    pub fn get(&self, number: &str) -> Option<&Entry> {
        self.entries.get(number)
    }

    /// All sessions sorted by number: numerically when the number is decimal, then by text.
    pub fn list(&self) -> Vec<&Entry> {
        let mut entries: Vec<&Entry> = self.entries.values().collect();
        entries.sort_by_key(|e| (e.record.number.parse::<u64>().ok(), e.record.number.clone()));
        entries
    }
}

/// The journal event that records a new session; its data is the whole record.
pub fn created_event(rec: &SessionRecord, project: &str) -> NewEvent {
    NewEvent {
        kind: "session_created".into(),
        project: project.into(),
        who: Who {
            role: rec.role,
            session: Some(rec.number.clone()),
            env: None,
            model: Some(EnvValue::Value(rec.model.clone())),
        },
        device: rec.device.clone(),
        package_version: Some(rec.system.package_version.clone()),
        data: serde_json::to_value(rec).unwrap_or(Value::Null),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{Effort, Permissions, RoleVariant, SystemRef};
    use kapel_model::Role;

    fn rec(number: &str, device: &str, role: Role, variant: RoleVariant) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: device.into(),
            folder: "f".into(),
            role,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant,
            resumes: None,
        }
    }

    fn journal_events(name: &str, items: Vec<NewEvent>) -> Vec<Recorded> {
        let dir = std::env::temp_dir().join(format!("kapel-registry-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut journal = kapel_journal::Journal::open(&dir.join("journal.jsonl")).unwrap();
        items
            .into_iter()
            .zip(1u64..)
            .map(|(item, seq)| journal.append(item.into_event(seq)).unwrap())
            .collect()
    }

    #[test]
    fn three_sessions_two_devices_keep_role_device_and_version() {
        let a = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let b = rec("2", "dev-b", Role::Executor, RoleVariant::Executor);
        let c = rec("3", "dev-a", Role::Reviewer, RoleVariant::Reviewer);
        let events = journal_events(
            "three",
            vec![created_event(&a, "p"), created_event(&b, "p"), created_event(&c, "p")],
        );
        let reg = Registry::from_events(&events);
        assert_eq!(reg.list().len(), 3);
        assert_eq!(
            reg.get("1").map(|e| (e.record.device.as_str(), e.record.role)),
            Some(("dev-a", Role::Executor))
        );
        assert_eq!(reg.get("2").map(|e| e.record.device.as_str()), Some("dev-b"));
        assert_eq!(
            reg.get("3").map(|e| (e.record.device.as_str(), e.record.role)),
            Some(("dev-a", Role::Reviewer))
        );
        assert!(reg.list().iter().all(|e| e.record.system.package_version == "1.2"));
        let numbers: Vec<&str> = reg.list().iter().map(|e| e.record.number.as_str()).collect();
        assert_eq!(numbers, ["1", "2", "3"]);
        assert!(reg.get("9").is_none());
        assert_eq!(reg.get("1").map(|e| &e.record), Some(&a));
        let ten = rec("10", "dev-b", Role::Executor, RoleVariant::Executor);
        let order = journal_events("order", vec![created_event(&ten, "p"), created_event(&b, "p")]);
        let reg = Registry::from_events(&order);
        let numbers: Vec<&str> = reg.list().iter().map(|e| e.record.number.as_str()).collect();
        assert_eq!(numbers, ["2", "10"]);
    }

    #[test]
    fn unknown_kind_is_ignored() {
        let a = rec("1", "dev-a", Role::Executor, RoleVariant::Executor);
        let b = rec("2", "dev-b", Role::Executor, RoleVariant::Executor);
        let mut note = created_event(&b, "p");
        note.kind = "session_note".into();
        let events = journal_events("unknown", vec![created_event(&a, "p"), note]);
        let reg = Registry::from_events(&events);
        assert_eq!(reg.list().len(), 1);
        assert!(reg.get("1").is_some());
        assert!(reg.get("2").is_none());
    }
}
