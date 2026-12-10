//! Setting changes, lists included, are journaled and replayed (R-106).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_metrics::settings::{DEFAULTS, Settings, SettingsError};
use kapel_model::Role;
use serde_json::{Value, from_value, to_value};

const KIND: &str = "setting_changed";
pub(crate) const CORE_LIMIT: &str = "rules_core_limit";
const LIST_KIND: &str = "list_setting_changed";
const SILENT: &str = "device_silent_secs";

/// Why a setting change was not made or the settings were not rebuilt.
#[derive(Debug, thiserror::Error)]
pub enum SettingsLogError {
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Core(#[from] CoreError),
    /// The data of a change cannot be written, or the data of a record does not parse.
    #[error("bad data of a setting change: {0}")]
    Data(#[from] serde_json::Error),
    /// The limit of the rules core changes only through `rulescheck::change_core_limit` (R-085).
    #[error("rules_core_limit is changed only together with a re-check of the rules core")]
    NeedsRecheck,
    /// With a silent time of zero every turn of the device desk faults (R-063).
    #[error("device_silent_secs must not be zero")]
    ZeroSilentTime,
}

fn append(core: &mut Core, project: &str, kind: &str, data: Value) -> Result<(), CoreError> {
    core.record(draft_in(project, kind, Role::Program, None, data))
        .map(drop)
}

/// Changes one value and journals it; the caller's settings change only after the write succeeded.
/// `rules_core_limit` is refused: its change must re-check the rules core.
/// Zero is refused for `device_silent_secs`.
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
    if name == CORE_LIMIT {
        return Err(SettingsLogError::NeedsRecheck);
    }
    if name == SILENT && new == 0 {
        return Err(SettingsLogError::ZeroSilentTime);
    }
    write_setting(core, settings, project, name, new, who, why, at_ms)
}

/// The writing part of a value change, for any name.
#[allow(clippy::too_many_arguments, reason = "the five fields of a change and where it goes")]
pub(crate) fn write_setting(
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
    settings_from_iter(events, project)
}

/// The same for events given one by one, such as the project's events from the index.
pub fn settings_from_iter<'a>(
    events: impl IntoIterator<Item = &'a Recorded>,
    project: &str,
) -> Result<Settings, SettingsLogError> {
    let mut values = Vec::new();
    let mut lists = Vec::new();
    for e in events.into_iter().map(Recorded::event).filter(|e| e.project == project) {
        let data = || e.data.clone().unwrap_or_default();
        match e.kind.as_str() {
            KIND => values.push(from_value(data())?),
            LIST_KIND => lists.push(from_value(data())?),
            _ => {}
        }
    }
    Ok(Settings::replay(DEFAULTS, &values)?.replay_lists(&lists)?)
}

/// The retries after a lost device that the project allows: its setting device_loss_retries, else the
/// default, also when the settings cannot be rebuilt (R-064, R-106).
pub fn device_loss_retries(events: &[Recorded], project: &str) -> u64 {
    let name = "device_loss_retries";
    settings_from_events(events, project)
        .ok()
        .and_then(|settings| settings.get(name))
        .or_else(|| Settings::default_of(name))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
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
        assert_eq!(back?, s);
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
    fn change_setting_refuses_the_rules_core_limit() -> R {
        let (_dir, mut core) = open("corelimit")?;
        let mut s = Settings::default();
        let before = core.events_after(0).len();
        let refused = change_setting(&mut core, &mut s, "p", CORE_LIMIT, 150, "center", "shorter", 1);
        assert!(matches!(refused, Err(SettingsLogError::NeedsRecheck)));
        assert_eq!((s, core.events_after(0).len()), (Settings::default(), before));
        Ok(())
    }

    #[test]
    fn change_setting_refuses_a_zero_silent_time() -> R {
        let (_dir, mut core) = open("silentzero")?;
        let mut s = Settings::default();
        let before = core.events_after(0).len();
        let refused = change_setting(&mut core, &mut s, "p", SILENT, 0, "owner", "off", 1);
        assert!(matches!(&refused, Err(e @ SettingsLogError::ZeroSilentTime) if e.to_string().contains(SILENT)));
        assert_eq!((s, core.events_after(0).len()), (Settings::default(), before));
        Ok(())
    }

    #[test]
    fn a_silent_time_of_one_and_zero_elsewhere_are_taken() -> R {
        let (_dir, mut core) = open("silentone")?;
        let mut s = Settings::default();
        change_setting(&mut core, &mut s, "p", SILENT, 1, "owner", "short", 1)?;
        change_setting(&mut core, &mut s, "p", "merge_window", 0, "owner", "none", 2)?;
        assert_eq!((s.get(SILENT), s.get("merge_window")), (Some(1), Some(0)));
        assert_eq!(settings_from_events(core.events_after(0), "p")?, s);
        Ok(())
    }

    #[test]
    fn a_failed_write_leaves_the_settings_as_before() -> R {
        let (_dir, mut core) = open("fail")?;
        let mut last = draft_in("kapel", "note", Role::Program, None, json!({}));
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
    fn device_loss_retries_is_the_project_value_else_the_default() -> R {
        let (_dir, mut core) = open("retries")?;
        let mut s = Settings::default();
        assert_eq!(device_loss_retries(core.events_after(0), "p"), 2);
        change_setting(&mut core, &mut s, "p", "device_loss_retries", 5, "owner", "more", 1)?;
        assert_eq!(device_loss_retries(core.events_after(0), "p"), 5);
        assert_eq!(device_loss_retries(core.events_after(0), "q"), 2);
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
