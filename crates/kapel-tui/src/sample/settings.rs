//! Sample data of the interface settings.

use super::Sample;
use crate::data::Refusal;
use crate::data::settings::{SettingRow, SettingsSource};

/// Sample state of the interface settings.
pub struct State {
    pub rows: Vec<SettingRow>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            rows: vec![row("language", &["ru", "en"]), row("notifications", &["on", "off"])],
        }
    }
}

/// A setting that starts at its first choice.
fn row(key: &str, choices: &[&str; 2]) -> SettingRow {
    SettingRow {
        key: key.to_owned(),
        value: choices[0].to_owned(),
        choices: choices.iter().map(|choice| (*choice).to_owned()).collect(),
    }
}

impl SettingsSource for Sample {
    fn settings(&self) -> Vec<SettingRow> {
        self.settings.rows.clone()
    }

    /// Refuses an unknown key and a value outside the choices.
    fn set_setting(&mut self, key: &str, value: &str) -> Result<(), Refusal> {
        let mut rows = self.settings.rows.iter_mut();
        let row = rows.find(|r| r.key == key).ok_or(Refusal::NotFound)?;
        if !row.choices.iter().any(|c| c == value) {
            return Err(Refusal::Invalid);
        }
        row.value = value.to_owned();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_changed() {
        let mut sample = Sample::default();
        let keys: Vec<String> = sample.settings().into_iter().map(|r| r.key).collect();
        assert_eq!(keys, ["language", "notifications"]);
        assert_eq!(sample.set_setting("language", "en"), Ok(()));
        assert_eq!(sample.set_setting("notifications", "off"), Ok(()));
        let values: Vec<String> = sample.settings().into_iter().map(|r| r.value).collect();
        assert_eq!(values, ["en", "off"]);
    }

    #[test]
    fn an_unknown_key_or_value_is_refused() {
        let mut sample = Sample::default();
        let before = sample.settings();
        assert_eq!(sample.set_setting("no such key", "en"), Err(Refusal::NotFound));
        assert_eq!(sample.set_setting("language", "off"), Err(Refusal::Invalid));
        assert_eq!(sample.settings(), before);
    }
}
