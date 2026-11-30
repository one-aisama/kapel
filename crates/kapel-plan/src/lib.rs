//! Kapel plan as a file: types for items and units, and parsing from TOML text.
mod types;
mod validate;
pub use types::{CutKind, Item, PlanError, PlanFile, Settings, Unit, parse_plan};
pub use validate::{PlanIssue, topological_order, validate_plan};
