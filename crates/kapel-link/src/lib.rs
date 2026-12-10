//! Crate kapel-link: the message types of the client link between the TUI and the core (R-120, R-125).

use serde::{Deserialize, Serialize};

pub mod action;
pub mod attempt;
pub mod conversation;
pub mod coverage;
pub mod declared;
pub mod health;
pub mod journal;
pub mod limits;
pub mod metrics;
pub mod newproject;
pub mod other;
pub mod page;
pub mod projects;
pub mod query;
pub mod sections;
pub mod stall;
pub mod system;
pub mod versions;
pub mod work;

pub use action::{Action, NewProject, Reply};
pub use attempt::{AttemptPage, AttemptStepRow, RunPage, RunRef, StepState, TestRow, TestState};
pub use conversation::{Conversation, ConversationEntry, OpenAsk, SessionDefaults};
pub use coverage::{CoverageGap, CoveragePage};
pub use declared::{
    ClauseHolder, ClauseMark, DeclaredChange, DeclaredGroup, DeclaredRow, GroupClauses, HolderKind, Norm, NormClause,
    NormsPage, SettingClass, SettingLevel,
};
pub use health::Health;
pub use journal::{JournalLine, JournalPage, NoteLine};
pub use limits::{LimitChange, LimitRow};
pub use metrics::{MetricEntry, MetricFigure, MetricLine};
pub use newproject::{Draft, STEPS, Step};
pub use other::{
    Ask, ConnectionRecordRow, ConnectionRow, DeviceCheck, DeviceDraft, DeviceRow, Folders, NewProjectChoices,
    Notification, NotificationKind, ProjectSettings, SettingRow, SystemRow,
};
pub use page::Page;
pub use projects::{
    ContextUse, DeviceFolder, FinishedSession, HotSpot, Limit, ModelTokens, ProjectInfo, ProjectRow, ProjectSessions,
    ProjectState, SessionNode, SessionState, StatusCount,
};
pub use query::Query;
pub use sections::{Document, EnvironmentSection, FullRunState, MergeSection, MergedUnit, QueuedUnit, TakenBy};
pub use stall::{HeldMerges, Stall};
pub use system::{SystemItem, SystemPage, SystemRecord, SystemSection, SystemVersion};
pub use versions::{KeptFile, KeptRow, VersionRow, VersionsPage};
pub use work::{
    FinishedJob, FinishedWork, Job, JobKind, JobOutcome, JobState, Jobs, Machine, Part, PartState, Processes,
    Structure, Work,
};

/// Version of the client link.
pub const LINK_VERSION: u32 = 1;

/// The result of a done action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Done {
    pub seq: Option<u64>,
}

/// Why a request over the link failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkError {
    Refused { reason: String },
    Unavailable { reason: String },
    Transport { reason: String },
}

/// The data the TUI reads and the owner actions it takes (R-120, R-125).
pub trait Link {
    fn page(&mut self, q: &Query) -> Result<Page, LinkError>;
    fn act(&mut self, a: &Action) -> Result<Done, LinkError>;
}
