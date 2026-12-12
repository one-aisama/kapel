//! Data and actions of the Notifications window (R-124).

use super::Refusal;

/// Why an item waits for the owner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoticeKind {
    Question,
    Release,
    Security,
    /// The usage of a subscription reached its threshold.
    Usage,
    /// Any other yes or no item.
    Other,
}

impl NoticeKind {
    /// Whether an item of this kind is answered by the digit of an option, not by yes or no.
    pub fn by_digit(self) -> bool {
        matches!(self, Self::Question | Self::Usage)
    }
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
    /// The options of an item answered by digit; empty for the other kinds, which are answered yes or no.
    pub options: Vec<String>,
    pub target: Target,
}

/// What the Notifications window reads and does.
pub trait NoticeSource {
    /// Every item that waits for the owner.
    fn notices(&self) -> Vec<Notice> {
        Vec::new()
    }

    /// Whether the last read failed and the items shown are the last ones that were read.
    fn waiting(&self) -> bool {
        false
    }

    /// Why nothing moves, when the core tells it; `None` when it does not or cannot be asked.
    fn stall(&self) -> Option<kapel_link::Stall> {
        None
    }

    /// The marked options of an item whose open question takes several answers; `None` for others.
    fn marks(&self, _id: &str) -> Option<Vec<usize>> {
        None
    }

    /// Answers a multi-answer question of an item with its marked options.
    fn send_marked_notice(&mut self, _id: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Answers an item; `option` counts from 0. For a yes or no item 0 is yes and 1 is no. In a
    /// multi-answer question the option is marked or unmarked and nothing is sent.
    fn answer_notice(&mut self, _id: &str, _option: usize) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Answers an item by an option that carries the reason the owner typed: a choice with the
    /// reason as its text for an item answered by digit, a no with the reason for the others.
    fn answer_with_reason(&mut self, _id: &str, _option: usize, _reason: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }
}
