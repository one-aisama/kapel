//! The journal of a unit: its events in journal order (R-098, R-125).

/// One event of the journal; its words stay as the core words them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct JournalEntry {
    /// The time of day of the event.
    pub time: String,
    pub kind: String,
    pub role: String,
    pub outcome: Option<String>,
}

/// The journal of a unit as far as its source gives it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct UnitJournal {
    pub lines: Vec<JournalEntry>,
    /// Whether events earlier than the first line exist.
    pub older: bool,
}
