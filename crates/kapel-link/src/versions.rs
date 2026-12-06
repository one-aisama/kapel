//! Types of the versions page of the client link: the fast and stable channels of a project (R-080, R-081, R-082).

use serde::{Deserialize, Serialize};

/// One version of the fast channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionRow {
    pub version: String,
    pub snapshot: u32,
    pub commit: String,
    pub stable: bool,
    /// For a restored version, the version whose code it holds.
    pub restored_of: Option<String>,
    /// The owner's latest recorded word on this version is a no.
    pub declined: bool,
}

/// The versions of a project, newest first, and the current stable number if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionsPage {
    pub current_stable: Option<String>,
    pub versions: Vec<VersionRow>,
}
