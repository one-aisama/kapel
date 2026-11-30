//! Version numbers and the fast channel: each green snapshot gets the next patch number.

use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl FromStr for Version {
    type Err = VersionError;
    fn from_str(s: &str) -> Result<Self, VersionError> {
        let parts: Vec<u32> = s
            .split('.')
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| VersionError::BadVersion)?;
        match parts[..] {
            [major, minor, patch] => Ok(Version { major, minor, patch }),
            _ => Err(VersionError::BadVersion),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionError {
    BadVersion,
    AlreadyPublished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRecord {
    pub version: Version,
    pub snapshot: u32,
}

/// A correction request tied to the version it was raised against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Correction {
    pub parent: Version,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Channels {
    pub versions: Vec<VersionRecord>,
    pub fast: Vec<Version>,
    pub stable: Vec<Version>,
    pub corrections: Vec<Correction>,
}

impl Channels {
    /// Gives a green snapshot the next patch number and puts it into the fast channel.
    pub fn publish_green(&mut self, snapshot: u32) -> Result<Version, VersionError> {
        if self.versions.iter().any(|r| r.snapshot == snapshot) {
            return Err(VersionError::AlreadyPublished);
        }
        let version = match self.versions.iter().map(|r| r.version).max() {
            Some(v) => Version {
                patch: v.patch + 1,
                ..v
            },
            None => Version {
                major: 0,
                minor: 1,
                patch: 0,
            },
        };
        self.versions.push(VersionRecord { version, snapshot });
        self.fast.push(version);
        Ok(version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        s.parse().unwrap()
    }

    fn two() -> Channels {
        let mut c = Channels::default();
        c.publish_green(10).unwrap();
        c.publish_green(11).unwrap();
        c
    }

    #[test]
    fn green_snapshots_get_next_patch() {
        let c = two();
        assert_eq!(c.fast, vec![v("0.1.0"), v("0.1.1")]);
        assert_eq!(c.versions[1].snapshot, 11);
    }

    #[test]
    fn duplicate_snapshot_is_error() {
        let mut c = two();
        assert_eq!(c.publish_green(10), Err(VersionError::AlreadyPublished));
    }

    #[test]
    fn parse_and_order() {
        assert!(v("0.4.10") > v("0.4.9"));
        assert_eq!(v("0.4.2").to_string(), "0.4.2");
        assert!("1.2".parse::<Version>().is_err());
        assert!("1.2.x".parse::<Version>().is_err());
        assert!("1.2.3.999".parse::<Version>().is_err());
    }
}
