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

/// A device and its state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceRow {
    pub id: String,
    pub state: String,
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
    pub options: Vec<String>,
    pub multi: bool,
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
    pub system: Option<String>,
    pub systems: Vec<String>,
    pub connections: Vec<ConnectionRow>,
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
