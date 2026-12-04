//! Sample data of the Norms page.

use super::Sample;
use crate::data::Refusal;
use crate::data::norms::{NormsSource, Setting, SettingChange, SettingGroup};

/// Sample state of the Norms page: the same settings for every project.
pub struct State {
    pub groups: Vec<SettingGroup>,
}

impl Default for State {
    fn default() -> Self {
        let review = setting("review before merge", "on", &["off", "on"]);
        let mut tests = setting("tests of a change", "off", &["off", "on"]);
        tests.is_default = false;
        tests.change = Some(SettingChange {
            who: "owner".to_owned(),
            when: "yesterday".to_owned(),
            why: "a prototype without tests yet".to_owned(),
        });
        let mut secrets = setting("secret scan", "on", &["off", "on"]);
        secrets.norm = Some("Secure development".to_owned());
        secrets.clause = Some("secrets stay out of the code".to_owned());
        Self {
            groups: vec![group("Quality", vec![review, tests]), group("Security", vec![secrets])],
        }
    }
}

/// A setting at its default that belongs to no norm.
fn setting(name: &str, value: &str, choices: &[&str]) -> Setting {
    Setting {
        name: name.to_owned(),
        value: value.to_owned(),
        is_default: true,
        change: None,
        norm: None,
        clause: None,
        choices: choices.iter().map(|choice| (*choice).to_owned()).collect(),
    }
}

fn group(name: &str, settings: Vec<Setting>) -> SettingGroup {
    SettingGroup {
        name: name.to_owned(),
        settings,
    }
}

impl NormsSource for Sample {
    fn setting_groups(&self, project: &str) -> Vec<SettingGroup> {
        if self.projects.projects.iter().any(|p| p.name == project) {
            self.norms.groups.clone()
        } else {
            Vec::new()
        }
    }

    /// Refuses a change without a reason, to a value outside the list or of an unknown setting.
    fn set_setting(&mut self, project: &str, name: &str, value: &str, why: &str) -> Result<(), Refusal> {
        if self.setting_groups(project).is_empty() {
            return Err(Refusal::NotFound);
        }
        let mut settings = self.norms.groups.iter_mut().flat_map(|g| &mut g.settings);
        let setting = settings.find(|s| s.name == name).ok_or(Refusal::NotFound)?;
        let listed = setting.choices.is_empty() || setting.choices.iter().any(|c| c == value);
        if why.is_empty() || !listed {
            return Err(Refusal::Invalid);
        }
        setting.value = value.to_owned();
        setting.is_default = false;
        setting.change = Some(SettingChange {
            who: "owner".to_owned(),
            when: "now".to_owned(),
            why: why.to_owned(),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_groups_with_one_changed_setting() {
        let sample = Sample::default();
        let groups = sample.setting_groups("shop-bot");
        assert_eq!(groups.len(), 2);
        let settings = groups.iter().flat_map(|g| &g.settings);
        let changed: Vec<&Setting> = settings.clone().filter(|s| !s.is_default).collect();
        assert_eq!(changed.len(), 1);
        assert!(changed[0].change.is_some());
        assert!(settings.clone().any(|s| s.norm.is_some() && s.clause.is_some()));
        assert!(settings.clone().all(|s| s.choices.contains(&s.value)));
        assert!(sample.setting_groups("no such project").is_empty());
    }
}
