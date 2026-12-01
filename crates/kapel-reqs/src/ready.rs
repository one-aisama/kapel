//! "Ready" belongs to a version: it is in the stable channel and has the owner's yes on its number (R-042).

use kapel_merge::version::{Channels, Version};
use kapel_word::{OwnerWord, Verdict, WordKind};

/// Why a version is not ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReady {
    NotStable,
    NoWord,
    OtherKind,
    OtherProject,
    OtherVersion,
    VerdictNo,
    NoVerdict,
}

/// A ready version with the owner's word that precedes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    pub version: Version,
    pub word: OwnerWord,
}

/// Says whether `version` of `project` is ready; only a version can be asked about.
pub fn ready(
    version: Version,
    channels: &Channels,
    project: &str,
    word: Option<&OwnerWord>,
) -> Result<Ready, NotReady> {
    if !channels.stable.contains(&version) {
        return Err(NotReady::NotStable);
    }
    let word = word.ok_or(NotReady::NoWord)?;
    if word.kind != WordKind::Version {
        return Err(NotReady::OtherKind);
    }
    if word.subject.project != project {
        return Err(NotReady::OtherProject);
    }
    if word.subject.target != version.to_string() {
        return Err(NotReady::OtherVersion);
    }
    match word.verdict {
        Some(Verdict::Yes) => Ok(Ready {
            version,
            word: word.clone(),
        }),
        Some(Verdict::No) => Err(NotReady::VerdictNo),
        None => Err(NotReady::NoVerdict),
    }
}

#[cfg(test)]
mod tests {
    use kapel_model::UnitStatus;
    use kapel_word::Subject;

    use super::*;

    const VERSION: Version = Version {
        major: 0,
        minor: 1,
        patch: 0,
    };

    fn yes() -> OwnerWord {
        OwnerWord {
            kind: WordKind::Version,
            text: " yes, release it\n".into(),
            subject: Subject {
                project: "kapel".into(),
                target: "0.1.0".into(),
            },
            at_ms: 1,
            verdict: Some(Verdict::Yes),
            reason: None,
            plan_change: None,
        }
    }

    fn stable() -> Channels {
        Channels {
            stable: vec![VERSION],
            ..Channels::default()
        }
    }

    fn ask(word: Option<&OwnerWord>) -> Result<Ready, NotReady> {
        ready(VERSION, &stable(), "kapel", word)
    }

    #[test]
    fn a_stable_version_with_the_yes_is_ready_and_carries_the_word() {
        let expected = Ready {
            version: VERSION,
            word: yes(),
        };
        assert_eq!(ask(Some(&yes())), Ok(expected));
    }

    #[test]
    fn a_version_outside_stable_is_not_ready() {
        let fast_only = Channels {
            fast: vec![VERSION],
            ..Channels::default()
        };
        let answer = ready(VERSION, &fast_only, "kapel", Some(&yes()));
        assert_eq!(answer, Err(NotReady::NotStable));
    }

    #[test]
    fn without_the_yes_on_this_version_it_is_not_ready() {
        assert_eq!(ask(None), Err(NotReady::NoWord));
        let refused = |change: fn(&mut OwnerWord)| {
            let mut word = yes();
            change(&mut word);
            ask(Some(&word))
        };
        assert_eq!(refused(|w| w.verdict = Some(Verdict::No)), Err(NotReady::VerdictNo));
        assert_eq!(refused(|w| w.verdict = None), Err(NotReady::NoVerdict));
        assert_eq!(refused(|w| w.kind = WordKind::View), Err(NotReady::OtherKind));
        assert_eq!(
            refused(|w| w.subject.project = "other".into()),
            Err(NotReady::OtherProject)
        );
        assert_eq!(
            refused(|w| w.subject.target = "0.1.1".into()),
            Err(NotReady::OtherVersion)
        );
    }

    #[test]
    fn no_unit_status_is_ready() -> Result<(), serde_json::Error> {
        use UnitStatus::*;
        let all: [UnitStatus; 11] = [
            InList,
            WaitsSlot,
            WaitsAnswer,
            Running,
            AtGate,
            InMergeQueue,
            Merged,
            RolledBack,
            Done,
            Stuck,
            Dropped,
        ];
        for status in all {
            assert_ne!(serde_json::to_value(status)?, "ready");
            assert_ne!(status.label(), "ready");
        }
        assert!(serde_json::from_str::<UnitStatus>("\"ready\"").is_err());
        Ok(())
    }
}
