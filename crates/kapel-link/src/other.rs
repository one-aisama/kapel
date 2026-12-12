//! Types of the connect, systems, notifications and settings pages of the client link (R-124, R-137, R-138, R-142).

use serde::{Deserialize, Serialize};

/// A connection of an environment, or one the owner added (R-140).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionRow {
    pub name: String,
    pub connected: bool,
    pub projects: Vec<String>,
    pub open_sessions: u32,
    /// The harness, the IDE of the connection.
    #[serde(default)]
    pub harness: String,
    /// The device of an added connection; empty for an environment.
    #[serde(default)]
    pub device: String,
    /// The owner's label of the account, never a secret; empty for an environment.
    #[serde(default)]
    pub login: String,
    /// The owner's model of the connection; empty when not chosen (R-013).
    #[serde(default)]
    pub model: String,
    /// The owner's effort of the connection; empty when not chosen (R-013).
    #[serde(default)]
    pub effort: String,
}

/// A connection record of a project: one harness with one login on one device (R-140).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionRecordRow {
    pub name: String,
    pub harness: String,
    /// The account label of the login, never a secret.
    pub login: String,
    pub device: String,
    pub connected: bool,
    /// Whether this is the primary connection of the project.
    pub primary: bool,
    pub open_sessions: u32,
}

/// A device and its state, with its card when the journal has one; the card fields stay empty otherwise (R-061, R-073).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceRow {
    pub id: String,
    pub state: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub os_version: String,
    #[serde(default)]
    pub memory_mib: u64,
    /// The names of the programs found on the device.
    #[serde(default)]
    pub programs: Vec<String>,
    #[serde(default)]
    pub projects: Vec<String>,
    /// `own` or `cloud`.
    #[serde(default)]
    pub kind: String,
}

/// The new device form as the owner filled it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceDraft {
    pub name: String,
    pub address: String,
    pub user: String,
    /// The path of the key file, never the key itself.
    pub key_path: String,
    pub work_folder: String,
}

/// What the probe of a drafted device found (R-061).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceCheck {
    pub os: String,
    pub memory_mib: u64,
    pub processor: String,
    /// The names of the programs found on the device.
    pub programs: Vec<String>,
}

/// A system projects are built by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemRow {
    pub name: String,
    pub archived: bool,
    pub projects: Vec<String>,
    pub copied_from: Option<String>,
}

/// What a notification is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    Permission,
    Question,
    VersionRelease,
    Security,
    /// The usage of a subscription reached its threshold.
    Usage,
    Other,
}

/// One question of a notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    pub question: String,
    /// The labels: what is sent back as the answer.
    pub options: Vec<String>,
    pub multi: bool,
    /// The description of each label, in the order of `options`; an empty one is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub descriptions: Vec<String>,
}

impl Ask {
    /// Each option as the owner is shown it: its label with its description.
    pub fn shown_options(&self) -> Vec<String> {
        let shown = |(k, label): (usize, &String)| match self.descriptions.get(k) {
            Some(description) if !description.is_empty() => format!("{label} — {description}"),
            _ => label.clone(),
        };
        self.options.iter().enumerate().map(shown).collect()
    }

    pub fn described(&self) -> bool {
        self.descriptions.iter().any(|description| !description.is_empty())
    }
}

/// An item that waits for the owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notification {
    pub id: String,
    pub project: String,
    pub kind: NotificationKind,
    pub title: String,
    pub session: Option<String>,
    pub options: Vec<String>,
    pub recommended: Option<u32>,
    pub questions: Vec<Ask>,
}

/// A setting with its value and choices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingRow {
    pub key: String,
    pub value: String,
    pub choices: Vec<String>,
}

/// The Settings tab of a project card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSettings {
    pub archived: bool,
    pub networked: bool,
    pub system: Option<String>,
    pub systems: Vec<String>,
    pub connections: Vec<ConnectionRow>,
    /// The declared languages whose types are not checked.
    pub types_not_checked: Vec<String>,
}

/// What a new project can be created with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewProjectChoices {
    pub connections: Vec<ConnectionRow>,
    pub devices: Vec<DeviceRow>,
    pub systems: Vec<String>,
}

/// The entries of a folder in the folder browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Folders {
    pub path: String,
    pub entries: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_option_is_shown_with_its_description_and_an_older_line_reads() -> Result<(), serde_json::Error> {
        let mut ask: Ask = serde_json::from_str(r#"{"question":"q","options":["3.x","Both"],"multi":true}"#)?;
        assert_eq!(ask.shown_options(), ["3.x", "Both"]);
        assert!(!ask.described());
        ask.descriptions = vec!["3.9 and later".to_string(), String::new()];
        assert_eq!(ask.shown_options(), ["3.x — 3.9 and later", "Both"]);
        assert!(ask.described());
        Ok(())
    }

    #[test]
    fn a_device_row_round_trips_and_an_older_line_still_reads() -> Result<(), serde_json::Error> {
        let row = DeviceRow {
            id: "d".to_string(),
            state: "in_pool".to_string(),
            os: "linux".to_string(),
            os_version: "6.1".to_string(),
            memory_mib: 2048,
            programs: vec!["git".to_string()],
            projects: vec!["p".to_string()],
            kind: "cloud".to_string(),
        };
        assert_eq!(serde_json::from_str::<DeviceRow>(&serde_json::to_string(&row)?)?, row);
        let old: DeviceRow = serde_json::from_str(r#"{"id":"d","state":"in_pool"}"#)?;
        assert_eq!(
            old,
            DeviceRow {
                id: "d".into(),
                state: "in_pool".into(),
                ..DeviceRow::default()
            }
        );
        Ok(())
    }

    #[test]
    fn a_connection_row_reads_without_the_choice_and_round_trips_with_it() -> Result<(), serde_json::Error> {
        let old: ConnectionRow =
            serde_json::from_str(r#"{"name":"c","connected":true,"projects":[],"open_sessions":0}"#)?;
        assert_eq!((old.model.as_str(), old.effort.as_str()), ("", ""));
        let row = ConnectionRow {
            model: "m".into(),
            effort: "high".into(),
            ..old
        };
        assert_eq!(
            serde_json::from_str::<ConnectionRow>(&serde_json::to_string(&row)?)?,
            row
        );
        Ok(())
    }
}
