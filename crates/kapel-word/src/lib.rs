//! Kapel words to the owner: closed lists such as the kinds of inbox items.

pub mod inbox_kind;
pub mod word;

pub use inbox_kind::InboxKind;
pub use word::{OwnerWord, Subject, Verdict, WordError, WordKind};
