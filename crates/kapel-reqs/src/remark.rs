//! The parent of a plan item made from the owner's remark: the remark or a version (R-033).

use kapel_merge::version::{Channels, Version};
use kapel_plan::Item;

const REMARK: &str = "remark:";
const VERSION: &str = "version:";

/// A recorded remark of the owner about the product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remark {
    pub id: String,
    pub text: String,
}

/// The parent named for the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parent<'a> {
    Remark(&'a str),
    Version(Version),
}

/// Why the parent was not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    UnknownRemark,
    UnknownVersion,
}

fn blank(value: &str) -> bool {
    value.trim().is_empty()
}

/// The parent as written in `Item::parent`, for a remark or a version that exists.
pub fn written_parent(parent: Parent<'_>, remarks: &[Remark], channels: &Channels) -> Result<String, Refusal> {
    match parent {
        Parent::Remark(id) => {
            let recorded = |r: &Remark| r.id == id && !blank(&r.id) && !blank(&r.text);
            if !remarks.iter().any(recorded) {
                return Err(Refusal::UnknownRemark);
            }
            Ok(format!("{REMARK}{id}"))
        }
        Parent::Version(version) => {
            if !channels.versions.iter().any(|r| r.version == version) {
                return Err(Refusal::UnknownVersion);
            }
            Ok(format!("{VERSION}{version}"))
        }
    }
}

/// Whether a parent of the item is written as a remark of the owner or a version.
pub fn is_remark_item(item: &Item) -> bool {
    item.parent.iter().any(|parent| {
        let remark = parent.strip_prefix(REMARK).is_some_and(|id| !blank(id));
        let version = parent.strip_prefix(VERSION);
        remark || version.is_some_and(|number| number.parse::<Version>().is_ok())
    })
}

#[cfg(test)]
mod tests {
    use kapel_merge::version::VersionError;

    use super::*;

    fn written(parent: Parent<'_>) -> Result<String, Refusal> {
        let remark = |id: &str, text: &str| Remark {
            id: id.into(),
            text: text.into(),
        };
        let remarks = [remark("7", "broke"), remark("8", " "), remark(" ", "not like that")];
        let mut channels = Channels::default();
        let published: Result<Version, VersionError> = channels.publish_green(1);
        assert!(published.is_ok());
        written_parent(parent, &remarks, &channels)
    }

    fn version(patch: u32) -> Parent<'static> {
        Parent::Version(Version {
            major: 0,
            minor: 1,
            patch,
        })
    }

    fn item(parent: &[&str]) -> Item {
        Item {
            id: "P-1".into(),
            title: "t".into(),
            parent: parent.iter().map(|p| p.to_string()).collect(),
            wave: 1,
            unclear: false,
            view: false,
        }
    }

    #[test]
    fn an_existing_remark_or_version_is_written() {
        assert_eq!(written(Parent::Remark("7")), Ok("remark:7".into()));
        assert_eq!(written(version(0)), Ok("version:0.1.0".into()));
    }

    #[test]
    fn a_missing_remark_is_refused() {
        for id in ["9", "8", " ", ""] {
            assert_eq!(written(Parent::Remark(id)), Err(Refusal::UnknownRemark), "{id:?}");
        }
    }

    #[test]
    fn a_missing_version_is_refused() {
        assert_eq!(written(version(1)), Err(Refusal::UnknownVersion));
    }

    #[test]
    fn only_a_remark_or_version_parent_makes_a_remark_item() {
        assert!(is_remark_item(&item(&["R-033", "remark:7"])));
        assert!(is_remark_item(&item(&["version:0.1.0"])));
        for other in ["R-033", "P-2", "remark:", "remark: ", "version:", "version:next"] {
            assert!(!is_remark_item(&item(&[other])), "{other}");
        }
        assert!(!is_remark_item(&item(&[])));
    }
}
