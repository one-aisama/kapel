//! Kapel words to the owner: closed lists such as the kinds of inbox items.

pub mod authority;
pub mod inbox_kind;
pub mod word;

pub use authority::{Origin, RecordError, Rejection, WordRecorder};
pub use inbox_kind::InboxKind;
pub use word::{OwnerWord, Subject, Verdict, WordError, WordKind};
