//! The baseline version number of the requirements and the three version fields of a project (R-028).

use std::fmt;

/// The number of a baseline version, from 1; only this module can build one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BaselineVersion(u32);

impl BaselineVersion {
    pub fn number(self) -> u32 {
        self.0
    }
}

/// The name of the version control tag; this module runs no version control.
impl fmt::Display for BaselineVersion {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "requirements-v{}", self.0)
    }
}

/// The three version fields of a project; `None` until a field is set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProjectVersions {
    pub baseline: Option<BaselineVersion>,
    pub release: Option<kapel_merge::version::Version>,
    pub package: Option<kapel_env::package::Version>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_name_is_the_tag_name() {
        let version = BaselineVersion(12);
        assert_eq!(version.to_string(), "requirements-v12");
        assert_eq!(version.number(), 12);
    }

    #[test]
    fn setting_one_version_field_keeps_the_others() {
        let mut versions = ProjectVersions::default();
        let baseline = Some(BaselineVersion(1));
        let release = Some(kapel_merge::version::Version {
            major: 0,
            minor: 1,
            patch: 0,
        });
        let package = Some(kapel_env::package::Version(7));
        versions.baseline = baseline;
        assert_eq!((versions.release, versions.package), (None, None));
        versions.release = release;
        assert_eq!((versions.baseline, versions.package), (baseline, None));
        versions.package = package;
        assert_eq!((versions.baseline, versions.release), (baseline, release));
    }
}
