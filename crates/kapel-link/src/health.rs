//! The health page of the client link: the journal write fault of the core (R-103).

use serde::{Deserialize, Serialize};

/// What the core reports about its own health.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Health {
    pub journal_fault: Option<String>,
}
