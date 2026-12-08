//! Owner actions of the client link and the replies to notifications (R-124, R-125, R-120, R-134..R-138, R-142).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{DeviceDraft, DeviceFolder};

/// The owner's reply to one notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum Reply {
    Allow,
    Deny { reason: String },
    Text { text: String },
    Answers { answers: BTreeMap<String, Vec<String>> },
    Yes { text: String },
    No { reason: String },
    Choice { index: u32, text: String },
}

/// What the steps of a new project have collected (R-142).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewProject {
    pub name: String,
    pub connection: String,
    pub device: String,
    pub folder: String,
    pub extra_connections: Vec<String>,
    pub extra_devices: Vec<DeviceFolder>,
    pub system: String,
    /// What the owner wants built, in their words; may be empty.
    #[serde(default)]
    pub idea: String,
}

/// One action of the owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Answer {
        notification: String,
        reply: Reply,
    },
    ArchiveProject {
        project: String,
    },
    ReturnProject {
        project: String,
    },
    SwitchSystem {
        project: String,
        system: String,
    },
    /// What the system does at the usage threshold (R-039); `action` is `stop` or `hand_over`.
    SetUsageAction {
        system: String,
        /// Sent as `at_threshold`: `action` is the tag of the line.
        #[serde(rename = "at_threshold")]
        action: String,
    },
    /// The owner marks a trigger of a check as "did not help" with a reason (R-089, R-097).
    MarkNotHelped {
        project: String,
        check: String,
        reason: String,
    },
    /// The model of a role of a system (R-013, R-106); `role` is `center`, `sub_center`, `executor`, `reviewer` or
    /// `runner`.
    SetRoleModel {
        system: String,
        role: String,
        model: String,
        why: String,
    },
    /// The owner connects the drafted device (R-061).
    ConnectDevice {
        draft: DeviceDraft,
    },
    /// The owner sets the projects the device is available to (R-061).
    AdmitDevice {
        device: String,
        projects: Vec<String>,
    },
    WithdrawDevice {
        device: String,
    },
    ReconnectDevice {
        device: String,
    },
    SetDevicePlaces {
        device: String,
        places: u32,
    },
    ConnectEnvironment {
        name: String,
    },
    DisconnectEnvironment {
        name: String,
    },
    /// `login` is the owner's account label, never a secret value.
    AddConnection {
        name: String,
        harness: String,
        login: String,
        device: String,
    },
    /// The connections a project lists from now on and its primary one (R-140).
    SetProjectConnections {
        project: String,
        connections: Vec<String>,
        primary: String,
    },
    /// The owner's login folder of a listed connection: a path, never a secret (R-140).
    SetConnectionDir {
        connection: String,
        dir: String,
    },
    ArchiveSystem {
        name: String,
    },
    CopySystem {
        source: String,
        name: String,
        owner_word: Option<String>,
    },
    CreateProject {
        project: NewProject,
    },
    /// Registers the project that `folder` of `device` already holds (R-142).
    AddProject {
        folder: String,
        device: String,
        connection: String,
        system: String,
    },
    /// Starts a session that changes the named system, or creates a new one when `system` is `None` (R-011, R-136).
    StartSystemSession {
        system: Option<String>,
        instruction: String,
    },
    CreateFolder {
        device: String,
        path: String,
    },
    SetSetting {
        key: String,
        value: String,
    },
    /// Changes a numeric setting of a project; the change stays in its history (R-106).
    SetLimit {
        project: String,
        name: String,
        value: u64,
        why: String,
    },
    /// The owner's change of a setting the system of a project declares (R-144, R-088); `value` of a word list
    /// separates the words by spaces.
    SetDeclared {
        project: String,
        name: String,
        value: String,
        why: String,
    },
    /// The owner's record that a project serves a network or stores user data (R-144, R-088).
    SetNetworked {
        project: String,
        value: bool,
    },
    AnswerStep {
        project: String,
        step: String,
        target: String,
        reply: Reply,
    },
    /// Starts a session of a project with the owner's parameters (R-004); `role`, `effort` and
    /// `permissions` are their serde names.
    NewSession {
        project: String,
        device: String,
        folder: String,
        role: String,
        model: String,
        effort: String,
        permissions: String,
        message: String,
    },
    /// Continues a closed session by its number (R-004).
    ContinueSession {
        number: String,
        message: String,
    },
    /// The owner's message to a session by its number (R-125).
    SendMessage {
        session: String,
        text: String,
    },
    /// The owner's command to a session by its number: `command` is one of compact, context, usage, model; `args` are its words (R-125).
    SessionCommand {
        session: String,
        command: String,
        args: Vec<String>,
    },
    /// The owner interrupts the running turn of a session by its number (R-125).
    InterruptSession {
        session: String,
    },
    /// The owner closes a session by its number (R-125).
    CloseSession {
        session: String,
    },
    /// A word of the owner that no page of a step or notification asks for; `kind` is the machine name of the word kind (R-020).
    GiveWord {
        project: String,
        kind: String,
        target: String,
        reply: Reply,
    },
    /// The owner withdraws a unit of a project, with the reason (R-047, R-021).
    WithdrawUnit {
        project: String,
        unit: String,
        reason: String,
    },
    /// The owner's remark about the product, about the version `version` when one is named (R-033).
    Remark {
        project: String,
        version: Option<String>,
        text: String,
    },
    /// The owner reports that the text rule `rule` was broken at `place`; `text` says what happened (R-087).
    ReportViolation {
        project: String,
        rule: String,
        place: String,
        text: String,
    },
    /// The owner's changed view of a project, in their own words (R-046).
    ChangeView {
        project: String,
        text: String,
    },
    /// The owner postpones or overrides the plan item of a unit by their own word; `outcome` is `defer` or
    /// `override`, `title` is the new wording of an override (R-045).
    PlanItemOutcome {
        project: String,
        unit: String,
        outcome: String,
        reason: String,
        title: Option<String>,
    },
    /// The owner's model and effort of a connection; a `None` keeps the old value (R-013, R-125).
    SetConnectionChoice {
        connection: String,
        model: Option<String>,
        effort: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_round_trips_through_one_json_line() -> Result<(), serde_json::Error> {
        let s = || "a\nb".to_string();
        let replies = [
            Reply::Allow,
            Reply::Deny { reason: s() },
            Reply::Text { text: s() },
            Reply::Answers {
                answers: BTreeMap::from([(s(), vec![s()])]),
            },
            Reply::Yes { text: s() },
            Reply::No { reason: s() },
            Reply::Choice { index: 1, text: s() },
        ];
        let project = NewProject {
            name: s(),
            connection: s(),
            device: s(),
            folder: s(),
            extra_connections: vec![s()],
            extra_devices: vec![DeviceFolder {
                device: s(),
                folder: s(),
            }],
            system: s(),
            idea: String::new(),
        };
        let mut actions = vec![
            Action::ArchiveProject { project: s() },
            Action::ReturnProject { project: s() },
            Action::SwitchSystem {
                project: s(),
                system: s(),
            },
            Action::SetUsageAction {
                system: s(),
                action: s(),
            },
            Action::MarkNotHelped {
                project: s(),
                check: s(),
                reason: s(),
            },
            Action::SetRoleModel {
                system: s(),
                role: s(),
                model: s(),
                why: s(),
            },
            Action::ConnectDevice {
                draft: DeviceDraft {
                    name: s(),
                    address: s(),
                    user: s(),
                    key_path: s(),
                    work_folder: s(),
                },
            },
            Action::AdmitDevice {
                device: s(),
                projects: vec![s(), s()],
            },
            Action::WithdrawDevice { device: s() },
            Action::ReconnectDevice { device: s() },
            Action::SetDevicePlaces { device: s(), places: 3 },
            Action::ConnectEnvironment { name: s() },
            Action::DisconnectEnvironment { name: s() },
            Action::AddConnection {
                name: s(),
                harness: s(),
                login: s(),
                device: s(),
            },
            Action::SetProjectConnections {
                project: s(),
                connections: vec![s()],
                primary: s(),
            },
            Action::SetConnectionDir {
                connection: s(),
                dir: s(),
            },
            Action::ArchiveSystem { name: s() },
            Action::CopySystem {
                source: s(),
                name: s(),
                owner_word: Some(s()),
            },
            Action::CopySystem {
                source: s(),
                name: s(),
                owner_word: None,
            },
            Action::CreateProject { project },
            Action::AddProject {
                folder: s(),
                device: s(),
                connection: s(),
                system: s(),
            },
            Action::StartSystemSession {
                system: Some(s()),
                instruction: s(),
            },
            Action::StartSystemSession {
                system: None,
                instruction: s(),
            },
            Action::CreateFolder { device: s(), path: s() },
            Action::SetSetting { key: s(), value: s() },
            Action::SetLimit {
                project: s(),
                name: s(),
                value: 3,
                why: s(),
            },
            Action::SetDeclared {
                project: s(),
                name: s(),
                value: s(),
                why: s(),
            },
            Action::SetNetworked {
                project: s(),
                value: true,
            },
            Action::AnswerStep {
                project: s(),
                step: s(),
                target: s(),
                reply: Reply::Yes { text: s() },
            },
            Action::NewSession {
                project: s(),
                device: s(),
                folder: s(),
                role: s(),
                model: s(),
                effort: s(),
                permissions: s(),
                message: s(),
            },
            Action::ContinueSession {
                number: s(),
                message: s(),
            },
            Action::SendMessage {
                session: s(),
                text: s(),
            },
            Action::SessionCommand {
                session: s(),
                command: s(),
                args: vec![s()],
            },
            Action::InterruptSession { session: s() },
            Action::CloseSession { session: s() },
            Action::GiveWord {
                project: s(),
                kind: s(),
                target: s(),
                reply: Reply::No { reason: s() },
            },
            Action::WithdrawUnit {
                project: s(),
                unit: s(),
                reason: s(),
            },
            Action::Remark {
                project: s(),
                version: Some(s()),
                text: s(),
            },
            Action::ReportViolation {
                project: s(),
                rule: s(),
                place: s(),
                text: s(),
            },
            Action::ChangeView {
                project: s(),
                text: s(),
            },
            Action::PlanItemOutcome {
                project: s(),
                unit: s(),
                outcome: s(),
                reason: s(),
                title: Some(s()),
            },
            Action::SetConnectionChoice {
                connection: s(),
                model: Some(s()),
                effort: None,
            },
        ];
        actions.extend(replies.map(|reply| Action::Answer {
            notification: s(),
            reply,
        }));
        for action in actions {
            let line = serde_json::to_string(&action)?;
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(serde_json::from_str::<Action>(&line)?, action);
        }
        Ok(())
    }

    #[test]
    fn an_unknown_action_is_refused() {
        assert!(serde_json::from_str::<Action>(r#"{"action":"unknown"}"#).is_err());
    }
}
