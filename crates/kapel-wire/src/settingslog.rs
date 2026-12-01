//! Setting changes, lists included, are journaled and replayed (R-106).

use crate::base::draft;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_metrics::settings::{DEFAULTS, Settings, SettingsError};
use kapel_model::Role;
use serde_json::{Value, from_value, to_value};

const KIND: &str = "setting_changed";
const LIST_KIND: &str = "list_setting_changed";

/// Why a setting change was not made or the settings were not rebuilt.
#[derive(Debug)]
pub enum SettingsLogError {
    Settings(SettingsError),
    Core(CoreError),
    /// The data of a change cannot be written, or the data of a record does not parse.
    Data(serde_json::Error),
}

impl From<SettingsError> for SettingsLogError {
    fn from(e: SettingsError) -> Self {
        Self::Settings(e)
    }
}

impl From<CoreError> for SettingsLogError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

impl From<serde_json::Error> for SettingsLogError {
    fn from(e: serde_json::Error) -> Self {
        Self::Data(e)
    }
}

fn append(core: &mut Core, project: &str, kind: &str, data: Value) -> Result<(), CoreError> {
    let mut event = draft(kind, Role::Program, None, data);
    event.project = project.to_string();
    core.record(event).map(drop)
}

/// Changes one value and journals it; the caller's settings change only after the write succeeded.
#[allow(clippy::too_many_arguments, reason = "the five fields of a change and where it goes")]
pub fn change_setting(
    core: &mut Core,
    settings: &mut Settings,
    project: &str,
    name: &str,
    new: u64,
    who: &str,
    why: &str,
    at_ms: u64,
) -> Result<(), SettingsLogError> {
    let mut next = settings.clone();
    next.change(name, new, who, why, at_ms)?;
    append(core, project, KIND, to_value(next.history().last())?)?;
    *settings = next;
    Ok(())
}

/// Like `change_setting`, for a list value.
#[allow(clippy::too_many_arguments, reason = "the five fields of a change and where it goes")]
pub fn change_list_setting(
    core: &mut Core,
    settings: &mut Settings,
    project: &str,
    name: &str,
    new: &[String],
    who: &str,
    why: &str,
    at_ms: u64,
) -> Result<(), SettingsLogError> {
    let mut next = settings.clone();
    next.change_list(name, new, who, why, at_ms)?;
    append(core, project, LIST_KIND, to_value(next.list_history().last())?)?;
    *settings = next;
    Ok(())
}

/// The settings of one project rebuilt from the events in order; a record that does not parse is an error.
pub fn settings_from_events(events: &[Recorded], project: &str) -> Result<Settings, SettingsLogError> {
    let mut values = Vec::new();
    let mut lists = Vec::new();
    for e in events.iter().map(Recorded::event).filter(|e| e.project == project) {
        let data = || e.data.clone().unwrap_or_default();
        match e.kind.as_str() {
            KIND => values.push(from_value(data())?),
            LIST_KIND => lists.push(from_value(data())?),
            _ => {}
        }
    }
    Ok(Settings::replay(DEFAULTS, &values)?.replay_lists(&lists)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn open(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("settingslog", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn value_and_list_changes_replay_after_reopening() -> R {
        let (dir, mut core) = open("replay")?;
        let (mut s, mut other) = (Settings::default(), Settings::default());
        let one = ["linux".to_string()];
        let two = ["linux".to_string(), "windows".to_string()];
        let done = [
            change_setting(&mut core, &mut s, "p", "merge_window", 6, "center", "room", 1),
            change_list_setting(&mut core, &mut s, "p", "required_systems", &one, "owner", "start", 2),
            change_setting(&mut core, &mut other, "q", "merge_window", 9, "center", "other", 3),
            change_setting(&mut core, &mut s, "p", "merge_window", 8, "center", "more", 4),
            change_list_setting(&mut core, &mut s, "p", "required_systems", &two, "owner", "both", 5),
        ];
        assert!(done.iter().all(Result::is_ok), "{done:?}");
        drop(core);
        let core = Core::open(&dir.join("j.jsonl"))?;
        let back = settings_from_events(core.events_after(0), "p");
        assert_eq!(back.map_err(|e| format!("{e:?}"))?, s);
        assert_eq!((s.history().len(), s.list_history().len()), (2, 2));
        Ok(())
    }

    #[test]
    fn refused_changes_leave_settings_and_journal() -> R {
        let (_dir, mut core) = open("refused")?;
        let mut s = Settings::default();
        let before = core.events_after(0).len();
        let value = change_setting(&mut core, &mut s, "p", "merge_window", 4, "center", "same", 1);
        let list = change_list_setting(&mut core, &mut s, "p", "required_systems", &[], "owner", "none", 2);
        assert!(matches!(value, Err(SettingsLogError::Settings(_))));
        assert!(matches!(list, Err(SettingsLogError::Settings(_))));
        assert_eq!((s, core.events_after(0).len()), (Settings::default(), before));
        Ok(())
    }

    #[test]
    fn a_failed_write_leaves_the_settings_as_before() -> R {
        let (_dir, mut core) = open("fail")?;
        let mut last = draft("note", Role::Program, None, json!({}));
        last.seq = u64::MAX;
        core.append(last)?;
        let mut s = Settings::default();
        let value = change_setting(&mut core, &mut s, "p", "merge_window", 6, "center", "room", 1);
        let one = ["linux".to_string()];
        let list = change_list_setting(&mut core, &mut s, "p", "required_systems", &one, "owner", "start", 2);
        assert!(matches!(value, Err(SettingsLogError::Core(_))));
        assert!(matches!(list, Err(SettingsLogError::Core(_))));
        assert_eq!(s, Settings::default());
        Ok(())
    }

    #[test]
    fn a_broken_record_refuses_the_replay() -> R {
        for (name, kind) in [("bad-value", KIND), ("bad-list", LIST_KIND)] {
            let (_dir, mut core) = open(name)?;
            append(&mut core, "p", kind, json!({"name": "merge_window"}))?;
            let back = settings_from_events(core.events_after(0), "p");
            assert!(matches!(back, Err(SettingsLogError::Data(_))), "{back:?}");
        }
        Ok(())
    }
}
