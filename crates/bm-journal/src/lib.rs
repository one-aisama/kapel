//! Build Manager event journal: the event envelope (R-100).
//! Time cannot be set from outside: `Recorded` has no public `Deserialize`.
//! ```compile_fail
//! let _ = serde_json::from_str::<bm_journal::Recorded>(r#"{"at_ms":5}"#);
//! ```

pub mod chain;
pub mod event;
pub mod read;
pub mod secrets;
pub mod state;
pub mod write;

pub use event::{Event, Recorded, Who};
pub use read::{ReadError, ReadOutcome, read_all};
pub use secrets::Secrets;
pub use state::{State, UnitState};
pub use write::{Journal, JournalError};
