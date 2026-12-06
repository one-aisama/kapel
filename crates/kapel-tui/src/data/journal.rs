//! The journal of a project: the events of all its units (R-104, R-107).

/// One event of a project; its words stay as the core words them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ProjectEvent {
    /// The time of day of the event.
    pub time: String,
    pub kind: String,
    /// The unit the event belongs to, when it belongs to one.
    pub unit: Option<String>,
    pub role: String,
    pub outcome: Option<String>,
}

/// The journal of a project as far as its source gives it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ProjectJournal {
    pub lines: Vec<ProjectEvent>,
    /// Whether events earlier than the first line exist.
    pub older: bool,
}
