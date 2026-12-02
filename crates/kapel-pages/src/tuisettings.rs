//! The TUI's own settings: the page rows and the owner's change, journaled (R-120, R-106).

use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::{Event, Recorded, Who};
use kapel_link::{Done, SettingRow};
use kapel_model::Role;
use serde_json::{Value, json};

/// Each setting: key, default, choices.
pub const KNOWN: [(&str, &str, &[&str]); 2] = [
    ("language", "ru", &["ru", "en"]),
    ("notifications", "on", &["on", "off"]),
];

fn text<'a>(event: &'a Event, field: &str) -> Option<&'a str> {
    event.data.as_ref()?.get(field)?.as_str()
}

/// The setting rows: the last valid change by the owner, else the default.
pub fn rows(events: &[Recorded]) -> Vec<SettingRow> {
    let changes: Vec<&Event> = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "tui_setting_changed" && e.who.role == Role::Owner)
        .collect();
    let row = |(key, default, choices): &(&str, &str, &[&str])| {
        let last = changes
            .iter()
            .rev()
            .filter(|e| text(e, "key") == Some(*key))
            .find_map(|e| text(e, "value").filter(|v| choices.contains(v)));
        SettingRow {
            key: key.to_string(),
            value: last.unwrap_or(default).to_string(),
            choices: choices.iter().map(ToString::to_string).collect(),
        }
    };
    KNOWN.iter().map(row).collect()
}

/// Changes a setting of the TUI; an unchanged value writes nothing.
pub fn set(core: &mut Core, key: &str, value: &str) -> Result<Done, Refusal> {
    let known = KNOWN
        .iter()
        .find(|(k, _, choices)| *k == key && choices.contains(&value));
    if known.is_none() {
        return Err(Refusal::Refused(format!("no setting {key} with the value {value}")));
    }
    if rows(core.events_after(0))
        .iter()
        .any(|r| r.key == key && r.value == value)
    {
        return Ok(Done { seq: None });
    }
    let data: Value = json!({"key": key, "value": value});
    let who = Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    };
    let event = Event {
        seq: 0,
        kind: "tui_setting_changed".to_string(),
        project: "kapel".to_string(),
        who,
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(data),
    };
    let seq = core
        .record(event)
        .map_err(|e| Refusal::Unavailable(e.to_string()))?
        .event()
        .seq;
    Ok(Done { seq: Some(seq) })
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn value(core: &Core, key: &str) -> Option<String> {
        rows(core.events_after(0))
            .into_iter()
            .find(|r| r.key == key)
            .map(|r| r.value)
    }

    #[test]
    fn settings_default_change_refuse_and_survive_reopening() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-tuiset-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let path = dir.0.join("j.jsonl");
        let mut core = Core::open(&path)?;
        assert_eq!(value(&core, "language").as_deref(), Some("ru"));
        assert!(
            set(&mut core, "language", "en")
                .map_err(|e| format!("{e:?}"))?
                .seq
                .is_some()
        );
        assert_eq!(value(&core, "language").as_deref(), Some("en"));
        assert!(matches!(set(&mut core, "language", "de"), Err(Refusal::Refused(_))));
        assert!(matches!(set(&mut core, "colour", "on"), Err(Refusal::Refused(_))));
        let count = core.events_after(0).len();
        assert_eq!(
            set(&mut core, "language", "en").map_err(|e| format!("{e:?}"))?.seq,
            None
        );
        assert_eq!(core.events_after(0).len(), count);
        drop(core);
        let core = Core::open(&path)?;
        assert_eq!(value(&core, "language").as_deref(), Some("en"));
        assert_eq!(value(&core, "notifications").as_deref(), Some("on"));
        Ok(())
    }
}
