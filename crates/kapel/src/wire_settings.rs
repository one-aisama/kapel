//! Rebuilds the settings from the journal, so that a recorded change reaches the running loop (R-106).

use kapel_core::core::Core;
use kapel_metrics::settings::Settings;
use kapel_wire::settingslog::settings_from_events;

/// The settings of `project` as the journal has them now.
fn refreshed(core: &Core, project: &str, _current: &Settings) -> Result<Settings, String> {
    settings_from_events(core.events_after(0), project).map_err(|e| e.to_string())
}

/// Takes the journal's settings; on an error keeps `settings` and prints the error once, until it changes.
pub fn refresh(core: &Core, project: &str, settings: &mut Settings, shown: &mut Option<String>) {
    match refreshed(core, project, settings) {
        Ok(fresh) => {
            *settings = fresh;
            *shown = None;
        }
        Err(e) if shown.as_deref() != Some(&e) => {
            eprintln!("kapel serve: settings not refreshed: {e}");
            *shown = Some(e);
        }
        Err(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_wire::settingslog::change_setting;
    use serde_json::{from_value, json};

    type R = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn a_change_is_seen_and_a_replay_error_keeps_the_old_settings() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-wire-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut current = Settings::default();
        change_setting(&mut core, &mut current, "p", "merge_window", 9, "center", "room", 1)?;
        let seen = refreshed(&core, "p", &Settings::default())?;
        assert_eq!(seen.get("merge_window"), Some(9));

        let bad = json!({"seq": 0, "kind": "setting_changed", "project": "p", "who": {"role": "program"}, "data": 1});
        core.record(from_value(bad)?)?;
        let mut kept = seen.clone();
        let mut shown = None;
        assert!(refreshed(&core, "p", &kept).is_err());
        refresh(&core, "p", &mut kept, &mut shown);
        assert_eq!((kept.get("merge_window"), shown.is_some()), (Some(9), true));
        Ok(())
    }
}
