//! Data and actions of the Notifications window (R-124).

use super::Refusal;

/// Why an item waits for the owner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoticeKind {
    Question,
    Release,
    Security,
    /// Any other yes or no item.
    Other,
}

/// What an item is about.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Target {
    /// A session, by id.
    Session(String),
    /// A project, by name.
    Project(String),
    /// A system, by name.
    System(String),
}

/// One item that waits for the owner.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Notice {
    pub id: String,
    /// Where the item comes from, as shown.
    pub source: String,
    pub text: String,
    pub kind: NoticeKind,
    /// The options of a question; empty for the other kinds, which are answered yes or no.
    pub options: Vec<String>,
    pub target: Target,
}

/// What the Notifications window reads and does.
pub trait NoticeSource {
    /// Every item that waits for the owner.
    fn notices(&self) -> Vec<Notice> {
        Vec::new()
    }

    /// Answers an item; `option` counts from 0. For a yes or no item 0 is yes and 1 is no.
    fn answer_notice(&mut self, _id: &str, _option: usize) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }
}
