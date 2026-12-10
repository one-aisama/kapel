//! Kapel event journal: the event envelope (R-100).
//! Time cannot be set from outside: `Recorded` has no public `Deserialize`.
//! ```compile_fail
//! let _ = serde_json::from_str::<kapel_journal::Recorded>(r#"{"at_ms":5}"#);
//! ```

pub mod chain;
pub mod corelog;
pub mod epoch;
pub mod event;
pub mod read;
pub mod secrets;
mod stamp;
pub mod state;
mod times;
pub mod write;

#[cfg(test)]
mod testdir;

pub use event::{Event, KAPEL_WIDE, Recorded, Times, Who};
pub use read::{ReadError, ReadOutcome, read_all};
pub use secrets::Secrets;
pub use state::{State, UnitState};
pub use write::{Journal, JournalError};
