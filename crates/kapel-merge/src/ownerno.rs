//! The owner's no on a stable version: a project setting chooses correction or rollback.

use crate::version::{Correction, Version};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoOnStable {
    CorrectionOnly,
    Rollback,
}

impl NoOnStable {
    pub fn parse(s: &str) -> Option<NoOnStable> {
        match s {
            "correction_only" => Some(NoOnStable::CorrectionOnly),
            "rollback" => Some(NoOnStable::Rollback),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            NoOnStable::CorrectionOnly => "correction_only",
            NoOnStable::Rollback => "rollback",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoAction {
    Correction(Correction),
    Rollback { restore: Version, release_as: Version },
}

/// Decides what the owner's no on `bad` does; `stable` is the previous stable version.
pub fn on_owner_no(setting: NoOnStable, stable: Version, bad: Version, newest: Version, reason: &str) -> NoAction {
    match setting {
        NoOnStable::CorrectionOnly => NoAction::Correction(Correction {
            parent: bad,
            reason: reason.to_string(),
        }),
        NoOnStable::Rollback => NoAction::Rollback {
            restore: stable,
            release_as: Version {
                patch: newest.patch + 1,
                ..newest
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(major: u32, minor: u32, patch: u32) -> Version {
        Version { major, minor, patch }
    }

    #[test]
    fn correction_only_keeps_stable() {
        let action = on_owner_no(
            NoOnStable::CorrectionOnly,
            v(0, 4, 1),
            v(0, 4, 2),
            v(0, 4, 2),
            "crashes",
        );
        let want = Correction {
            parent: v(0, 4, 2),
            reason: "crashes".to_string(),
        };
        assert_eq!(action, NoAction::Correction(want));
    }

    #[test]
    fn rollback_restores_previous_stable_as_new_version() {
        let action = on_owner_no(NoOnStable::Rollback, v(0, 4, 1), v(0, 4, 2), v(0, 4, 2), "crashes");
        assert_eq!(
            action,
            NoAction::Rollback {
                restore: v(0, 4, 1),
                release_as: v(0, 4, 3)
            }
        );
    }

    #[test]
    fn release_as_is_above_newest() {
        let action = on_owner_no(NoOnStable::Rollback, v(0, 4, 1), v(0, 4, 2), v(0, 4, 5), "x");
        match action {
            NoAction::Rollback { release_as, .. } => assert!(release_as > v(0, 4, 5)),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parse_valid_and_invalid() {
        for s in [NoOnStable::CorrectionOnly, NoOnStable::Rollback] {
            assert_eq!(NoOnStable::parse(s.as_str()), Some(s));
        }
        for s in ["", "Rollback", "correction", "rollback "] {
            assert_eq!(NoOnStable::parse(s), None);
        }
    }
}
