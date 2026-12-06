//! Version growth by the kind of change of the units in a snapshot.

use crate::version::Version;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Fix,
    Feature,
    Breaking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    PatchOnly,
    ByKind,
}

pub fn next(previous: Version, rule: Rule, kinds: &[Kind]) -> Version {
    let highest = match rule {
        Rule::PatchOnly => None,
        Rule::ByKind => kinds.iter().max().copied(),
    };
    let Version { major, minor, patch } = previous;
    match highest {
        Some(Kind::Breaking) => Version {
            major: major.saturating_add(1),
            minor: 0,
            patch: 0,
        },
        Some(Kind::Feature) => Version {
            major,
            minor: minor.saturating_add(1),
            patch: 0,
        },
        _ => Version {
            major,
            minor,
            patch: patch.saturating_add(1),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREVIOUS: Version = Version {
        major: 1,
        minor: 2,
        patch: 3,
    };

    fn grown(rule: Rule, kinds: &[Kind]) -> String {
        next(PREVIOUS, rule, kinds).to_string()
    }

    #[test]
    fn fix_and_feature_raise_minor() {
        assert_eq!(grown(Rule::ByKind, &[Kind::Fix, Kind::Feature]), "1.3.0");
    }

    #[test]
    fn breaking_raises_major() {
        assert_eq!(
            grown(Rule::ByKind, &[Kind::Feature, Kind::Breaking, Kind::Fix]),
            "2.0.0"
        );
    }

    #[test]
    fn patch_only_ignores_kinds() {
        assert_eq!(grown(Rule::PatchOnly, &[Kind::Breaking]), "1.2.4");
    }

    #[test]
    fn fix_or_no_kind_raises_patch() {
        assert_eq!(grown(Rule::ByKind, &[Kind::Fix]), "1.2.4");
        assert_eq!(grown(Rule::ByKind, &[]), "1.2.4");
    }
}
