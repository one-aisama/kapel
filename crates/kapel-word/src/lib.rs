//! Kapel words to the owner: closed lists such as the kinds of inbox items.

pub mod authority;
pub mod inbox;
pub mod inbox_kind;
pub mod reason;
pub mod route;
pub mod word;

pub use authority::{AuthError, Origin, ProtectedAction, RecordError, Rejection, WordRecorder, authorize};
pub use inbox::{Answer, AnswerError, Inbox, InboxError, InboxItem, ItemState};
pub use inbox_kind::InboxKind;
pub use reason::{CallCounter, CallReason, Trigger, classify, inbox_entry_for, inbox_kind_for};
pub use route::{Question, Route, RouteRefusal, RuleClass, may_answer, raise_now, route, to_inbox_item};
pub use word::{OwnerWord, PlanChange, Subject, Verdict, WordError, WordKind};
