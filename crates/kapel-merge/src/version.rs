//! Version numbers and the fast channel: each green snapshot gets the next patch number.

use crate::growth;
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
        let canonical =
            |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && (p == "0" || !p.starts_with('0'));
        if !s.split('.').all(canonical) {
            return Err(VersionError::BadVersion);
        }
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
    NoWord,
    WordMismatch,
    UnknownVersion,
    ReasonRequired,
    AlreadyStable,
}

impl fmt::Display for VersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BadVersion => "A version is three numbers separated by dots, without leading zeros.",
            Self::AlreadyPublished => "This snapshot already has a version.",
            Self::NoWord => "There is no word of the owner for this release.",
            Self::WordMismatch => "The owner's word is about another version.",
            Self::UnknownVersion => "The version is not in the fast channel.",
            Self::ReasonRequired => "A refusal needs a reason.",
            Self::AlreadyStable => "The version is already stable.",
        })
    }
}

impl std::error::Error for VersionError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRecord {
    pub version: Version,
    pub snapshot: u32,
}

/// The owner's recorded answer about a version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub version: Version,
    pub approved: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseEvent {
    Released { version: Version },
    Declined { version: Version, reason: String },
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
        self.publish_green_by(snapshot, growth::Rule::PatchOnly, &[])
    }

    /// Gives a green snapshot a number grown from the highest published version by the rule.
    pub fn publish_green_by(
        &mut self,
        snapshot: u32,
        rule: growth::Rule,
        kinds: &[growth::Kind],
    ) -> Result<Version, VersionError> {
        if self.versions.iter().any(|r| r.snapshot == snapshot) {
            return Err(VersionError::AlreadyPublished);
        }
        let version = match self.versions.iter().map(|r| r.version).max() {
            Some(v) => growth::next(v, rule, kinds),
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

    /// Moves a version to stable only with the owner's matching approving word.
    pub fn release(&mut self, word: Option<&Word>, version: &Version) -> Result<ReleaseEvent, VersionError> {
        let word = word.ok_or(VersionError::NoWord)?;
        if word.version != *version {
            return Err(VersionError::WordMismatch);
        }
        if !self.fast.contains(version) {
            return Err(VersionError::UnknownVersion);
        }
        if word.approved {
            if self.stable.contains(version) {
                return Err(VersionError::AlreadyStable);
            }
            self.stable.push(*version);
            return Ok(ReleaseEvent::Released { version: *version });
        }
        let reason = word
            .reason
            .clone()
            .filter(|r| !r.trim().is_empty())
            .ok_or(VersionError::ReasonRequired)?;
        self.corrections.push(Correction {
            parent: *version,
            reason: reason.clone(),
        });
        Ok(ReleaseEvent::Declined {
            version: *version,
            reason,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        s.parse().unwrap()
    }

    fn word(s: &str, approved: bool, reason: Option<&str>) -> Word {
        Word {
            version: v(s),
            approved,
            reason: reason.map(String::from),
        }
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
    fn feature_snapshot_grows_by_rule() {
        let mut c = Channels::default();
        c.publish_green_by(1, growth::Rule::PatchOnly, &[]).unwrap();
        c.versions[0].version = v("1.2.3");
        let mut by_kind = c.clone();
        let kinds = [growth::Kind::Fix, growth::Kind::Feature];
        assert_eq!(
            by_kind.publish_green_by(2, growth::Rule::ByKind, &kinds),
            Ok(v("1.3.0"))
        );
        assert_eq!(c.publish_green_by(2, growth::Rule::PatchOnly, &kinds), Ok(v("1.2.4")));
    }

    #[test]
    fn first_version_ignores_rule() {
        let mut c = Channels::default();
        let kinds = [growth::Kind::Breaking];
        assert_eq!(c.publish_green_by(1, growth::Rule::ByKind, &kinds), Ok(v("0.1.0")));
    }

    #[test]
    fn duplicate_snapshot_is_error() {
        let mut c = two();
        let before = c.clone();
        assert_eq!(c.publish_green(10), Err(VersionError::AlreadyPublished));
        assert_eq!(c.fast, before.fast);
        assert_eq!(c.versions, before.versions);
    }

    #[test]
    fn release_needs_matching_word() {
        let mut c = two();
        assert_eq!(c.release(None, &v("0.1.0")), Err(VersionError::NoWord));
        assert!(c.stable.is_empty());
        let w = word("0.1.1", true, None);
        assert_eq!(c.release(Some(&w), &v("0.1.0")), Err(VersionError::WordMismatch));
        let w = word("0.9.9", true, None);
        assert_eq!(c.release(Some(&w), &v("0.9.9")), Err(VersionError::UnknownVersion));
    }

    #[test]
    fn approved_word_moves_to_stable_once() {
        let mut c = two();
        let w = word("0.1.1", true, None);
        let ev = c.release(Some(&w), &v("0.1.1"));
        assert_eq!(ev, Ok(ReleaseEvent::Released { version: v("0.1.1") }));
        assert_eq!(c.stable, vec![v("0.1.1")]);
        assert!(c.fast.contains(&v("0.1.1")));
        assert_eq!(c.release(Some(&w), &v("0.1.1")), Err(VersionError::AlreadyStable));
    }

    #[test]
    fn no_with_reason_records_correction() {
        let mut c = two();
        let w = word("0.1.0", false, Some("button is broken"));
        assert!(matches!(
            c.release(Some(&w), &v("0.1.0")),
            Ok(ReleaseEvent::Declined { .. })
        ));
        assert!(c.stable.is_empty());
        assert_eq!(c.corrections[0].parent, v("0.1.0"));
        assert_eq!(c.corrections[0].reason, "button is broken");
    }

    #[test]
    fn no_without_reason_is_error() {
        let mut c = two();
        let w = word("0.1.0", false, None);
        assert_eq!(c.release(Some(&w), &v("0.1.0")), Err(VersionError::ReasonRequired));
        assert!(c.corrections.is_empty());
    }

    const ERRORS: [VersionError; 7] = [
        VersionError::BadVersion,
        VersionError::AlreadyPublished,
        VersionError::NoWord,
        VersionError::WordMismatch,
        VersionError::UnknownVersion,
        VersionError::ReasonRequired,
        VersionError::AlreadyStable,
    ];

    #[test]
    fn error_texts_are_non_empty_and_differ() {
        let texts: Vec<String> = ERRORS.iter().map(ToString::to_string).collect();
        for (i, text) in texts.iter().enumerate() {
            assert!(!text.trim().is_empty());
            assert!(!texts[..i].contains(text), "{text}");
        }
    }

    #[test]
    fn error_passes_through_question_mark_as_boxed_error() {
        fn parse(s: &str) -> Result<Version, Box<dyn std::error::Error>> {
            Ok(s.parse::<Version>()?)
        }
        let err = parse("1.2").unwrap_err();
        assert_eq!(err.to_string(), VersionError::BadVersion.to_string());
    }

    #[test]
    fn parse_and_order() {
        assert!(v("0.4.10") > v("0.4.9"));
        assert_eq!(v("0.4.2").to_string(), "0.4.2");
        assert!("1.2".parse::<Version>().is_err());
        assert!("1.2.x".parse::<Version>().is_err());
        assert!("1.2.3.999".parse::<Version>().is_err());
        for bad in ["+1.2.3", "01.2.3", "1.02.3", "1..3", "1.2.-3"] {
            assert!(bad.parse::<Version>().is_err(), "{bad}");
        }
        assert_eq!(v("0.0.0").to_string(), "0.0.0");
    }
}
