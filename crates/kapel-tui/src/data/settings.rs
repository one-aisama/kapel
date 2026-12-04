//! Data of the interface settings: each setting with its value and choices (R-120, R-125).

use crate::data::Refusal;

/// One setting of the interface, all by string ids.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SettingRow {
    pub key: String,
    pub value: String,
    /// The values to choose from.
    pub choices: Vec<String>,
}

/// What the settings window reads and changes.
pub trait SettingsSource {
    /// The settings of the interface.
    fn settings(&self) -> Vec<SettingRow> {
        Vec::new()
    }

    /// Changes the setting with this key.
    fn set_setting(&mut self, _key: &str, _value: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;

    #[test]
    fn offline_has_no_settings_and_changes_none() {
        assert!(Offline.settings().is_empty());
        assert_eq!(Offline.set_setting("language", "en"), Err(Refusal::Unavailable));
    }
}
