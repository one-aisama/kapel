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
    /// What the release of this version kept, if it kept anything (R-152).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<KeptRow>,
    /// The list of changes this version was published with (R-151).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog: Option<String>,
    /// The release of this version waits for a run slot: the limiter said it was busy.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waits_slot: bool,
}

/// The files, hashes and build record a released version keeps (R-152).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptRow {
    pub files: Vec<KeptFile>,
    pub commit: String,
    pub package_version: u32,
    pub commands: Vec<String>,
    /// The folder the released files are stored in (R-152).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// One released file and its hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptFile {
    pub path: String,
    pub sha256: String,
}

/// The versions of a project, newest first, and the current stable number if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionsPage {
    pub current_stable: Option<String>,
    pub versions: Vec<VersionRow>,
    /// The setting that keeps release files is off, so releases go without them (R-152).
    #[serde(default)]
    pub release_files_off: bool,
}

#[cfg(test)]
mod tests {
    use super::{KeptFile, KeptRow, VersionRow, VersionsPage};

    #[test]
    fn a_row_with_kept_makes_a_round_trip_and_an_old_line_defaults() -> Result<(), serde_json::Error> {
        let file = KeptFile {
            path: "app.bin".into(),
            sha256: "ab12".into(),
        };
        let row = VersionRow {
            version: "0.1.0".into(),
            snapshot: 1,
            commit: "aaa".into(),
            stable: true,
            restored_of: None,
            declined: false,
            kept: Some(KeptRow {
                files: vec![file],
                commit: "aaa".into(),
                package_version: 2,
                commands: vec!["build".into()],
                folder: Some("out".into()),
            }),
            changelog: Some("## 0.1.0".into()),
            waits_slot: false,
        };
        let page = VersionsPage {
            current_stable: Some("0.1.0".into()),
            versions: vec![row],
            release_files_off: true,
        };
        let text = serde_json::to_string(&page)?;
        assert_eq!(serde_json::from_str::<VersionsPage>(&text)?, page);
        let old = r#"{"current_stable":null,"versions":[{"version":"0.1.0","snapshot":1,
            "commit":"aaa","stable":false,"restored_of":null,"declined":false}]}"#;
        let read: VersionsPage = serde_json::from_str(old)?;
        assert!(!read.release_files_off);
        assert_eq!(read.versions.first().map(|r| &r.kept), Some(&None));
        assert_eq!(read.versions.first().map(|r| &r.changelog), Some(&None));
        Ok(())
    }
}
