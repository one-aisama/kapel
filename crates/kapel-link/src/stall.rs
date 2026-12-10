//! The stall fact of the client link: why nothing moves (R-124).

use serde::{Deserialize, Serialize};

/// What holds the merges of one project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldMerges {
    pub project: String,
    pub files: Vec<String>,
}

/// Why nothing moves: the held merges and the counts of what waits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stall {
    pub held: Vec<HeldMerges>,
    pub waits_owner: u32,
    pub stuck: u32,
    pub waits_slot: u32,
    pub slot_reasons: Vec<(String, u32)>,
}
