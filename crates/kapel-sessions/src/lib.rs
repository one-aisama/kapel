//! Kapel sessions: session parameter types and the session record (R-004, R-013).

pub mod decision;
pub mod params;
pub mod record;
pub mod state;

pub use decision::{Asker, Class, Decision, Effect, Pattern, PermRequest, PermRule, decide};
pub use params::{Effort, ParamError, Permissions, RoleVariant, SystemRef, variant_for};
pub use record::{NewSession, SessionError, SessionRecord};
pub use state::{SessionState, TransitionError, Trigger, next};
