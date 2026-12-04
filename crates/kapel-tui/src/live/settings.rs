//! The live interface settings: the rows of the link and the owner's change of one (R-125).

use kapel_link::{Action, Page, Query};

use super::Live;
use crate::data::Refusal;
use crate::data::settings::{SettingRow, SettingsSource};

/// A setting of the link as a setting of the window.
fn setting(row: kapel_link::SettingRow) -> SettingRow {
    SettingRow {
        key: row.key,
        value: row.value,
        choices: row.choices,
    }
}

impl SettingsSource for Live {
    fn settings(&self) -> Vec<SettingRow> {
        match self.page(&Query::Settings) {
            Some(Page::Settings(rows)) => rows.into_iter().map(setting).collect(),
            _ => Vec::new(),
        }
    }

    fn set_setting(&mut self, key: &str, value: &str) -> Result<(), Refusal> {
        self.act(&Action::SetSetting {
            key: key.to_owned(),
            value: value.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError};

    use super::super::tests::live;
    use super::*;

    #[test]
    fn settings_are_mapped_and_a_change_is_sent() {
        let choices = vec!["ru".to_owned(), "en".to_owned()];
        let row = kapel_link::SettingRow {
            key: "language".to_owned(),
            value: "ru".to_owned(),
            choices: choices.clone(),
        };
        let (mut source, sent) = live(Ok(Page::Settings(vec![row])), Ok(Done { seq: None }));
        let expected = SettingRow {
            key: "language".to_owned(),
            value: "ru".to_owned(),
            choices,
        };
        assert_eq!(source.settings(), [expected]);
        assert_eq!(source.set_setting("language", "en"), Ok(()));
        let action = Action::SetSetting {
            key: "language".to_owned(),
            value: "en".to_owned(),
        };
        assert_eq!(*sent.borrow(), [action]);
    }

    #[test]
    fn a_refused_change_gives_a_refusal() {
        let reason = "no".to_owned();
        let refused = Err(LinkError::Refused { reason });
        let (mut source, _) = live(Ok(Page::Settings(Vec::new())), refused);
        assert_eq!(source.set_setting("language", "en"), Err(Refusal::Invalid));
    }

    #[test]
    fn a_failed_link_gives_no_settings_and_refuses_the_change() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, _) = live(Err(error.clone()), Err(error));
        assert!(source.settings().is_empty());
        assert_eq!(source.set_setting("language", "en"), Err(Refusal::Unavailable));
    }
}
