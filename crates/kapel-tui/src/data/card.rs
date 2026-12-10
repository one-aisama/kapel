//! Data and actions of the project card (R-125, R-127).

use crate::data::Refusal;
use crate::data::journal::ProjectJournal;
use crate::text::t;

/// Where a work stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkState {
    Active,
    Waiting,
    Stuck,
    WaitsAnswer,
    WaitsRun,
    Removed,
    Postponed,
    New,
}

/// One work inside a section.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Work {
    pub id: String,
    pub title: String,
    pub state: WorkState,
    pub note: Option<String>,
    /// The reason of the latest wait for a slot.
    pub wait: Option<String>,
}

/// The state of a section, derived from its live works.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PartState {
    Active,
    Waiting,
    Empty,
}

/// A part or sub-part; the tree of sections never changes.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Section {
    pub title: String,
    /// The item of this part carries the owner's view (R-045).
    pub view: bool,
    pub sections: Vec<Section>,
    pub works: Vec<Work>,
}

impl Section {
    /// Active when a live work is active, waiting when only waiting,
    /// stuck or new works are live; removed and postponed works do not count.
    pub fn state(&self) -> PartState {
        let own = self.works.iter().map(|w| w.state);
        let subs = self.sections.iter().map(|s| s.state());
        let mut state = PartState::Empty;
        for w in own {
            match w {
                WorkState::Active => return PartState::Active,
                WorkState::Waiting | WorkState::New => state = PartState::Waiting,
                WorkState::Stuck | WorkState::WaitsAnswer | WorkState::WaitsRun => state = PartState::Waiting,
                WorkState::Removed | WorkState::Postponed => {}
            }
        }
        for s in subs {
            match s {
                PartState::Active => return PartState::Active,
                PartState::Waiting => state = PartState::Waiting,
                PartState::Empty => {}
            }
        }
        state
    }
}

/// One finished work: its date, name and the unit that made it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DoneWork {
    pub date: String,
    pub name: String,
    pub unit: String,
    /// "merged", "done", "removed" or "postponed".
    pub outcome: String,
}

/// The structure of a project and the journal of finished works.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Structure {
    pub parts: Vec<Section>,
    /// Each finished work.
    pub done: Vec<DoneWork>,
}

/// Token use of one model.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TokenUse {
    pub model: String,
    pub percent: u32,
    pub amount: String,
}

/// A device and the folder of the project on it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Folder {
    pub device: String,
    pub dir: String,
    pub primary: bool,
}

/// Where a connection of a project stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LinkState {
    Connected,
    LimitUsed,
    NoLogin,
    Disconnected,
}

impl LinkState {
    /// The visible name of the state.
    pub fn label(self) -> String {
        t(match self {
            Self::Connected => "common.link_connected",
            Self::LimitUsed => "common.link_limit",
            Self::NoLogin => "common.link_no_login",
            Self::Disconnected => "common.link_off",
        })
    }
}

/// One connection of a project (R-127, R-140).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Link {
    pub id: String,
    /// Harness and account.
    pub label: String,
    pub model: String,
    pub effort: String,
    pub state: LinkState,
    /// Used part of the limit; absent when the source does not know it.
    pub limit_percent: Option<u32>,
}

/// The Information and Settings tabs of a project card.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CardInfo {
    pub folders: Vec<Folder>,
    pub repository: String,
    pub tokens: Vec<TokenUse>,
    pub links: Vec<Link>,
    pub system: String,
    /// The owner's record that the project serves a network or stores user data (R-144).
    pub networked: bool,
    /// The declared languages whose types are not checked.
    pub types_not_checked: Vec<String>,
    /// Sessions of all time, when the source knows it.
    pub sessions_total: Option<u32>,
    /// Jobs of all time, when the source knows it.
    pub jobs_total: Option<u32>,
    /// Each hot spot: its path with its number of changes (R-111).
    pub hot_spots: Vec<(String, u32)>,
}

/// A unit waiting in the merge queue.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WaitingUnit {
    pub unit: String,
    /// Why the unit cannot merge; absent when nothing blocks it.
    pub blocked: Option<String>,
}

/// The full run that took a merged unit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FullRun {
    pub green: bool,
    /// Absent when an earlier green result was reused.
    pub run: Option<u64>,
}

/// A unit that was merged, with the commit that carried it, the date and its full run.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MergedWork {
    pub unit: String,
    pub commit: Option<String>,
    pub at: String,
    /// Absent when no full run has taken the unit yet.
    pub full_run: Option<FullRun>,
}

/// The merge section of a project (R-107).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct MergeState {
    /// The head that left the main branch red.
    pub red_head: Option<String>,
    pub waiting: Vec<WaitingUnit>,
    /// The merged units, newest first.
    pub merged: Vec<MergedWork>,
}

/// A connected document of a project.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Document {
    pub name: String,
    pub path: String,
}

/// The environment of a project (R-107, R-084).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Environment {
    /// Version of the system's package; absent when the source does not know it.
    pub package_version: Option<String>,
    /// Why the systems cannot be read, when they cannot.
    pub package_unreadable: Option<String>,
    pub rules: Vec<String>,
    pub documents: Vec<Document>,
}

/// One change of a numeric setting.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LimitChange {
    pub was: u64,
    pub became: u64,
    pub who: String,
    pub why: String,
}

/// A numeric setting of a project with the history of its changes (R-106).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Limit {
    pub name: String,
    pub value: u64,
    pub history: Vec<LimitChange>,
}

/// Where a version of the fast channel stands (R-080, R-081).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VersionState {
    /// The owner said yes.
    Released,
    /// Waits for the owner's word.
    Waits,
    Fast,
    /// The owner said no.
    Declined,
}

impl VersionState {
    /// The visible name of the state.
    pub fn label(self) -> String {
        t(match self {
            Self::Released => "card.version_released",
            Self::Waits => "card.version_waits",
            Self::Fast => "card.version_fast",
            Self::Declined => "card.version_declined",
        })
    }
}

/// One version of a project.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VersionLine {
    pub version: String,
    pub state: VersionState,
    pub commit: Option<String>,
    /// For a restored version, the version whose code it holds.
    pub restored_of: Option<String>,
    /// Path and sha256 of each released file the version keeps (R-152).
    pub kept: Vec<(String, String)>,
    /// How the version was built: short commit, package version and commands.
    pub build: Option<String>,
    /// Group headings and entries of the version's list of changes (R-151).
    pub changes: Vec<String>,
    /// The folder the kept files are stored in (R-152).
    pub folder: Option<String>,
}

/// The versions of a project, newest first (R-107).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Versions {
    pub current_stable: Option<String>,
    pub rows: Vec<VersionLine>,
    /// Releases go without files because the setting is off (R-152).
    pub release_files_off: bool,
}

/// The topic gaps of a project's requirements and the requirements no test names (R-148, R-149).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Coverage {
    /// Topic and note.
    pub gaps: Vec<(String, String)>,
    pub untested: Vec<u32>,
    pub total: u32,
    /// The share of requirements no test names.
    pub share_percent: u32,
    /// False when no table exists.
    pub traced: bool,
}

/// The value of one entry of a metric (R-105, R-107).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum MetricValue {
    /// A number shown with one decimal.
    Number(String),
    Share {
        part: u64,
        whole: u64,
    },
    NotChecked,
    NoData,
}

impl MetricValue {
    /// The text at the right edge of a row.
    pub fn label(&self) -> String {
        match self {
            Self::Number(n) => n.clone(),
            Self::Share { part, whole } => format!("{part}/{whole}"),
            Self::NotChecked => t("card.metric_not_checked"),
            Self::NoData => t("card.metric_no_data"),
        }
    }
}

/// One metric of a project: its name, definition and keyed values.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Metric {
    pub name: String,
    pub definition: String,
    pub entries: Vec<(String, MetricValue)>,
}

/// What the project card reads and does.
pub trait CardSource {
    /// The structure of the project with this name.
    fn structure(&self, _project: &str) -> Structure {
        Structure::default()
    }

    fn set_work_state(&mut self, _project: &str, _work: &str, _state: WorkState) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Writes the owner's word on the work.
    fn set_owner_word(&mut self, _project: &str, _work: &str, _text: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Adds a new work to the section that holds this work.
    fn add_remark(&mut self, _project: &str, _work: &str, _text: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Marks a trigger of the check as "did not help" with the owner's reason (R-089, R-097).
    fn mark_not_helped(&mut self, _project: &str, _check: &str, _reason: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Reports that the text rule was broken at the place; the text says what happened (R-087).
    fn report_violation(&mut self, _project: &str, _rule: &str, _place: &str, _text: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Starts a change of the project's view with the owner's text (R-046).
    fn change_view(&mut self, _project: &str, _text: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// The information of the project with this name.
    fn card_info(&self, _project: &str) -> Option<CardInfo> {
        None
    }

    /// The merge section of the project with this name.
    fn merge_state(&self, _project: &str) -> Option<MergeState> {
        None
    }

    /// The events of all units of the project with this name.
    fn project_journal(&self, _project: &str) -> Option<ProjectJournal> {
        None
    }

    /// The environment of the project with this name.
    fn environment(&self, _project: &str) -> Option<Environment> {
        None
    }

    /// The versions of the project with this name.
    fn versions(&self, _project: &str) -> Option<Versions> {
        None
    }

    /// The requirements coverage of the project with this name.
    fn coverage(&self, _project: &str) -> Option<Coverage> {
        None
    }

    /// The metrics of the project with this name.
    fn metrics(&self, _project: &str) -> Option<Vec<Metric>> {
        None
    }

    /// The numeric settings of the project with this name.
    fn limits(&self, _project: &str) -> Vec<Limit> {
        Vec::new()
    }

    /// Changes a numeric setting of the project and keeps the reason in its history (R-106).
    fn set_limit(&mut self, _project: &str, _name: &str, _value: u64, _why: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Names and descriptions of the systems a project can use.
    fn systems_to_choose(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    fn set_project_system(&mut self, _project: &str, _system: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Names of all connections a project can list.
    fn connections_to_choose(&self) -> Vec<String> {
        Vec::new()
    }

    /// Lists these connections for the project and makes `primary` its primary one (R-140).
    fn set_project_links(&mut self, _project: &str, _links: &[String], _primary: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Moves the connection to its next model.
    fn cycle_link_model(&mut self, _project: &str, _link: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Moves the connection to its next effort.
    fn cycle_link_effort(&mut self, _project: &str, _link: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Records whether the project serves a network or stores user data (R-144).
    fn set_networked(&mut self, _project: &str, _value: bool) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(id: &str, state: WorkState) -> Work {
        let title = id.to_owned();
        Work {
            id: title.clone(),
            title,
            state,
            note: None,
            wait: None,
        }
    }

    #[test]
    fn state_ignores_removed_and_postponed() {
        let works = vec![work("a", WorkState::Removed), work("b", WorkState::Postponed)];
        let mut sec = Section {
            works,
            ..Section::default()
        };
        assert_eq!(sec.state(), PartState::Empty);
        let sub = Section {
            works: vec![work("c", WorkState::New)],
            ..Section::default()
        };
        sec.sections.push(sub);
        assert_eq!(sec.state(), PartState::Waiting);
    }

    #[test]
    fn a_section_of_stuck_and_held_works_is_waiting() {
        for state in [WorkState::Stuck, WorkState::WaitsAnswer, WorkState::WaitsRun] {
            let sec = Section {
                works: vec![work("a", state)],
                ..Section::default()
            };
            assert_eq!(sec.state(), PartState::Waiting);
        }
    }

    #[test]
    fn a_source_gives_no_merge_environment_or_limits_by_default() {
        struct Bare;
        impl CardSource for Bare {}
        assert_eq!(Bare.merge_state("p"), None);
        assert_eq!(Bare.environment("p"), None);
        assert_eq!(Bare.versions("p"), None);
        assert_eq!(Bare.metrics("p"), None);
        assert_eq!(Bare.limits("p"), Vec::new());
        assert_eq!(Bare.set_limit("p", "n", 1, "y"), Err(Refusal::Unavailable));
        assert_eq!(Bare.mark_not_helped("p", "c", "y"), Err(Refusal::Unavailable));
        assert!(Bare.connections_to_choose().is_empty());
        assert_eq!(Bare.set_project_links("p", &[], "c"), Err(Refusal::Unavailable));
    }

    #[test]
    fn link_state_labels() {
        for (state, key) in [
            (LinkState::Connected, "common.link_connected"),
            (LinkState::LimitUsed, "common.link_limit"),
            (LinkState::NoLogin, "common.link_no_login"),
            (LinkState::Disconnected, "common.link_off"),
        ] {
            assert_eq!(state.label(), t(key));
            assert_ne!(state.label(), key);
        }
    }

    #[test]
    fn version_state_labels() {
        for (state, key) in [
            (VersionState::Released, "card.version_released"),
            (VersionState::Waits, "card.version_waits"),
            (VersionState::Fast, "card.version_fast"),
            (VersionState::Declined, "card.version_declined"),
        ] {
            assert_eq!(state.label(), t(key));
            assert_ne!(state.label(), key);
        }
    }
}
