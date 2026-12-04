//! Data of the Norms page: the declared settings of a project by group (R-143, R-144).

/// The latest change of a setting.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SettingChange {
    pub who: String,
    /// When it was made, as shown.
    pub when: String,
    pub why: String,
}

/// One declared setting of a project.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Setting {
    pub name: String,
    pub value: String,
    pub is_default: bool,
    /// `None` while the setting was never changed.
    pub change: Option<SettingChange>,
    /// The norm and its clause that the setting belongs to, if any.
    pub norm: Option<String>,
    pub clause: Option<String>,
    /// The values to choose from; empty for a number or a list of words.
    pub choices: Vec<String>,
}

/// One group of declared settings.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SettingGroup {
    pub name: String,
    pub settings: Vec<Setting>,
}

/// What the Norms page reads.
pub trait NormsSource {
    /// The groups of settings of the project with this name.
    fn setting_groups(&self, _project: &str) -> Vec<SettingGroup> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;

    #[test]
    fn offline_has_no_settings() {
        assert!(Offline.setting_groups("shop-bot").is_empty());
    }
}
