//! Kapel sessions: session parameter types and the session record (R-004, R-013).

pub mod params;
pub mod record;

pub use params::{Effort, ParamError, Permissions, RoleVariant, SystemRef, variant_for};
pub use record::{NewSession, SessionError, SessionRecord};
