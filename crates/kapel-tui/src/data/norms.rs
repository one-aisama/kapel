//! Data of the Norms page: the declared settings of a project by group (R-143, R-144).

use crate::data::Refusal;
pub use kapel_link::HolderKind;

/// What holds a clause of a norm, or why nothing does.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Mark {
    /// The kind and the name of each element that holds the clause.
    Held(Vec<(HolderKind, String)>),
    /// Switched off, with the reason.
    Off(String),
    TextOnly,
    Gap,
}

/// One norm a system applies; each clause is its title and mark.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Norm {
    pub name: String,
    pub version: String,
    pub clauses: Vec<(String, Mark)>,
}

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
    /// The norm clauses of the group that checks hold, and those switched off.
    pub held_by_checks: u32,
    pub switched_off: u32,
}

/// What the Norms page reads.
pub trait NormsSource {
    /// The groups of settings of the project with this name.
    fn setting_groups(&self, _project: &str) -> Vec<SettingGroup> {
        Vec::new()
    }

    /// The norms of the system of the project with this name.
    fn norms(&self, _project: &str) -> Vec<Norm> {
        Vec::new()
    }

    /// Changes a setting of the project, with the reason of the change.
    fn set_setting(&mut self, _project: &str, _name: &str, _value: &str, _why: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;

    #[test]
    fn offline_has_no_settings_and_changes_none() {
        assert!(Offline.setting_groups("shop-bot").is_empty());
        assert!(Offline.norms("shop-bot").is_empty());
        let set = Offline.set_setting("shop-bot", "secret scan", "off", "why");
        assert_eq!(set, Err(Refusal::Unavailable));
    }
}
