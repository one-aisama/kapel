//! "Ready" belongs to a version: it is in the stable channel and has the owner's yes on its number (R-042).

use kapel_journal::Recorded;
use kapel_merge::version::Version;
use kapel_word::{OwnerWord, Verdict};

use crate::releaselog::{latest_version_word, release_position};

/// Why a version is not ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReady {
    NotStable,
    NoWord,
    VerdictNo,
    NoVerdict,
    OldBaseline,
}

/// A ready version with the owner's word that stood before its release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    pub version: Version,
    pub word: OwnerWord,
}

/// Says whether `version` of `project` is ready; only a version can be asked about.
/// `events` are in journal order: positions decide, never times.
pub fn ready(version: Version, project: &str, events: &[Recorded]) -> Result<Ready, NotReady> {
    let released = release_position(events, project, version).ok_or(NotReady::NotStable)?;
    let before = events.get(..released).unwrap_or_default();
    let word = yes_of(latest_version_word(before, project, version))?;
    // A later word wins over the one the release stood on.
    yes_of(latest_version_word(events, project, version))?;
    Ok(Ready { version, word })
}

/// Like [`ready`], and when a baseline `current` exists the release must carry exactly that baseline.
/// A release without the field is old when a baseline exists.
pub fn ready_on(version: Version, project: &str, events: &[Recorded], current: Option<u32>) -> Result<Ready, NotReady> {
    let found = ready(version, project, events)?;
    let Some(current) = current else { return Ok(found) };
    let released = release_position(events, project, version).ok_or(NotReady::NotStable)?;
    let baseline = events
        .get(released)
        .and_then(|e| e.event().data.as_ref()?.get("baseline")?.as_u64());
    if baseline == Some(u64::from(current)) {
        Ok(found)
    } else {
        Err(NotReady::OldBaseline)
    }
}

/// The word, if there is one and it says yes.
fn yes_of(word: Option<OwnerWord>) -> Result<OwnerWord, NotReady> {
    let word = word.ok_or(NotReady::NoWord)?;
    match word.verdict {
        Some(Verdict::Yes) => Ok(word),
        Some(Verdict::No) => Err(NotReady::VerdictNo),
        None => Err(NotReady::NoVerdict),
    }
}

#[cfg(test)]
mod tests {
    use kapel_model::UnitStatus;
    use serde_json::{Value, json};

    use super::*;
    use crate::releaselog::journaled;
    use crate::releaselog::tests::{release, word};

    const VERSION: Version = Version {
        major: 0,
        minor: 1,
        patch: 0,
    };

    fn released() -> Value {
        release("version_released", "p", "0.1.0")
    }

    fn yes() -> Value {
        word("yes", 1)
    }

    fn verdict(verdict: Value) -> Value {
        let mut event = word("later", 2);
        event["data"]["verdict"] = verdict;
        event
    }

    fn ask(name: &str, events: &[Value]) -> Result<Ready, NotReady> {
        ready(VERSION, "p", &journaled(name, events))
    }

    #[test]
    fn a_yes_before_the_release_is_ready_and_carries_that_word() {
        let word_of = |answer: Result<Ready, NotReady>| answer.map(|r| (r.version, r.word.text));
        let expected = Ok((VERSION, "yes".to_string()));
        assert_eq!(word_of(ask("ready", &[yes(), released()])), expected);
        let again = [yes(), released(), verdict(json!("no")), word("again", 3)];
        assert_eq!(word_of(ask("again", &again)), expected);
    }

    #[test]
    fn without_a_release_of_this_project_it_is_not_stable() {
        let elsewhere = release("version_released", "q", "0.1.0");
        assert_eq!(ask("elsewhere", &[yes(), elsewhere]), Err(NotReady::NotStable));
        let declined = release("version_declined", "p", "0.1.0");
        assert_eq!(ask("declined", &[yes(), declined]), Err(NotReady::NotStable));
    }

    #[test]
    fn the_yes_must_stand_before_the_release() {
        assert_eq!(ask("no-word", &[released()]), Err(NotReady::NoWord));
        assert_eq!(ask("late-yes", &[released(), yes()]), Err(NotReady::NoWord));
        for (name, pointer, value) in [
            ("kind", "/data/kind", "view"),
            ("project", "/data/subject/project", "q"),
            ("version", "/data/subject/target", "0.1.1"),
        ] {
            let mut other = yes();
            if let Some(field) = other.pointer_mut(pointer) {
                *field = json!(value);
            }
            assert_eq!(ask(name, &[other, released()]), Err(NotReady::NoWord), "{name}");
        }
    }

    #[test]
    fn a_no_or_a_missing_verdict_refuses_before_and_after_the_release() {
        let no = || verdict(json!("no"));
        let silent = || verdict(Value::Null);
        let early_no = [yes(), no(), released()];
        assert_eq!(ask("early-no", &early_no), Err(NotReady::VerdictNo));
        let late_no = [yes(), released(), no()];
        assert_eq!(ask("late-no", &late_no), Err(NotReady::VerdictNo));
        let early = [yes(), silent(), released()];
        assert_eq!(ask("early-silent", &early), Err(NotReady::NoVerdict));
        let late = [yes(), released(), silent()];
        assert_eq!(ask("late-silent", &late), Err(NotReady::NoVerdict));
    }

    #[test]
    fn a_release_is_ready_only_on_the_current_baseline() {
        let on = |baseline: Option<u32>, current: Option<u32>| {
            let mut event = released();
            if let Some(n) = baseline {
                event["data"]["baseline"] = json!(n);
            }
            let events = journaled(&format!("on-{baseline:?}-{current:?}"), &[yes(), event]);
            ready_on(VERSION, "p", &events, current).map(|r| r.version)
        };
        assert_eq!(on(Some(2), Some(2)), Ok(VERSION));
        assert_eq!(on(Some(1), Some(2)), Err(NotReady::OldBaseline));
        assert_eq!(on(None, Some(2)), Err(NotReady::OldBaseline));
        assert_eq!(on(None, None), Ok(VERSION));
        assert_eq!(on(Some(1), None), Ok(VERSION));
    }

    #[test]
    fn a_baseline_does_not_hide_why_a_version_is_not_ready() {
        let events = journaled("not-stable", &[yes()]);
        assert_eq!(ready_on(VERSION, "p", &events, Some(1)), Err(NotReady::NotStable));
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
