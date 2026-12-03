//! Types of the page of one system of the client link: its parts and histories (R-084, R-136).

use serde::{Deserialize, Serialize};

/// One system with its parts and histories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemPage {
    pub name: String,
    pub version: u32,
    pub archived: bool,
    pub copied_from: Option<String>,
    pub projects: Vec<String>,
    pub sections: Vec<SystemSection>,
    pub package_history: Vec<SystemVersion>,
    pub history: Vec<SystemRecord>,
}

/// A section of the parts of a system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemSection {
    pub title: String,
    pub items: Vec<SystemItem>,
}

/// One part of a system, with its description and storage location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemItem {
    pub id: String,
    pub description: String,
    pub location: String,
}

/// One version of the package of a system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemVersion {
    pub version: u32,
    pub session: String,
    pub location: String,
    pub description: String,
}

/// One journal record of the history of a system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemRecord {
    pub seq: u64,
    pub session: Option<String>,
    pub what: String,
}
