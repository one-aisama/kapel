//! A version moving to stable is recorded in the journal (R-042).

use crate::base::draft;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_merge::version::{Channels, ReleaseEvent, Version, VersionError, Word};
use kapel_model::Role;
use serde_json::{Value, json};

const RELEASED: &str = "version_released";
const DECLINED: &str = "version_declined";

/// Why a release was not made.
#[derive(Debug)]
pub enum ReleaseError {
    Refused(VersionError),
    Core(CoreError),
}

impl From<VersionError> for ReleaseError {
    fn from(e: VersionError) -> Self {
        Self::Refused(e)
    }
}

impl From<CoreError> for ReleaseError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

/// Why the releases were not rebuilt from the journal; `seq` is the event at fault.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReplayError {
    /// A field of the event is missing or bad.
    #[error("release event {seq} has a missing or bad field")]
    Unreadable { seq: u64 },
    #[error("release event {seq} was refused: {cause:?}")]
    Refused { seq: u64, cause: VersionError },
}

/// Applies the owner's word to a copy of the channels and appends `version_released` or
/// `version_declined` (R-042, R-099).
/// Journal first: the channels change only after the write succeeded.
/// A refusal changes and records nothing.
pub fn release_version(
    core: &mut Core,
    project: &str,
    channels: &mut Channels,
    word: Option<&Word>,
    version: &Version,
) -> Result<ReleaseEvent, ReleaseError> {
    let mut next = channels.clone();
    let outcome = next.release(word, version)?;
    let (kind, data) = match &outcome {
        ReleaseEvent::Released { version } => (RELEASED, json!({"project": project, "version": version.to_string()})),
        ReleaseEvent::Declined { version, reason } => (
            DECLINED,
            json!({"project": project, "version": version.to_string(), "reason": reason}),
        ),
    };
    let mut event = draft(kind, Role::Program, None, data);
    event.project = project.to_string();
    core.record(event)?;
    *channels = next;
    Ok(outcome)
}

/// The owner's answer a release record stands for; `None` if a field is missing or bad.
fn recorded_word(approved: bool, data: Option<&Value>) -> Option<Word> {
    let text = |field: &str| data?.get(field)?.as_str();
    let reason = if approved {
        None
    } else {
        Some(text("reason")?.to_string())
    };
    Some(Word {
        version: text("version")?.parse().ok()?,
        approved,
        reason,
    })
}

/// Applies one project's recorded answers in journal order to channels that already hold the
/// published fast versions; the channels change only if all of them apply.
pub fn replay_releases(channels: &mut Channels, project: &str, events: &[Recorded]) -> Result<(), ReplayError> {
    let mut next = channels.clone();
    for e in events.iter().map(Recorded::event).filter(|e| e.project == project) {
        let approved = match e.kind.as_str() {
            RELEASED => true,
            DECLINED => false,
            _ => continue,
        };
        let seq = e.seq;
        let word = recorded_word(approved, e.data.as_ref()).ok_or(ReplayError::Unreadable { seq })?;
        next.release(Some(&word), &word.version)
            .map_err(|cause| ReplayError::Refused { seq, cause })?;
    }
    *channels = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A fresh journal and channels with one version in the fast channel.
    fn setup(name: &str) -> Result<(TestDir, Core, Channels, Version), Box<dyn std::error::Error>> {
        let dir = TestDir::new("release", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        let mut channels = Channels::default();
        let version = channels.publish_green(1).map_err(|e| format!("{e:?}"))?;
        Ok((dir, core, channels, version))
    }

    fn word(version: Version, approved: bool, reason: Option<&str>) -> Word {
        Word {
            version,
            approved,
            reason: reason.map(String::from),
        }
    }

    #[test]
    fn a_released_version_is_read_back_after_reopen() -> R {
        let (dir, mut core, mut channels, v) = setup("released")?;
        let before = core.events_after(0).len() as u64;
        let yes = word(v, true, None);
        let outcome = release_version(&mut core, "p", &mut channels, Some(&yes), &v);
        assert!(matches!(outcome, Ok(ReleaseEvent::Released { version }) if version == v));
        assert_eq!(channels.stable, [v]);
        drop(core);
        let core = Core::open(&dir.join("j.jsonl"))?;
        let events: Vec<_> = core
            .events_after(before)
            .iter()
            .map(|r| r.event())
            .filter(|e| e.kind != "core_started")
            .collect();
        assert_eq!(events.len(), 1);
        let e = events[0];
        assert_eq!((e.kind.as_str(), e.project.as_str()), ("version_released", "p"));
        assert_eq!(e.who.role, Role::Program);
        assert_eq!(e.data, Some(json!({"project": "p", "version": "0.1.0"})));
        Ok(())
    }

    #[test]
    fn without_a_word_nothing_changes_and_nothing_is_recorded() -> R {
        let (_dir, mut core, mut channels, v) = setup("refused")?;
        let (before, events) = (channels.clone(), core.events_after(0).len());
        let outcome = release_version(&mut core, "p", &mut channels, None, &v);
        assert!(matches!(outcome, Err(ReleaseError::Refused(VersionError::NoWord))));
        assert_eq!(channels, before);
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }

    #[test]
    fn a_declined_answer_keeps_the_correction_and_records_it() -> R {
        let (_dir, mut core, mut channels, v) = setup("declined")?;
        let events = core.events_after(0).len();
        let no = word(v, false, Some("broken"));
        let outcome = release_version(&mut core, "p", &mut channels, Some(&no), &v);
        assert!(matches!(outcome, Ok(ReleaseEvent::Declined { .. })));
        assert_eq!(channels.corrections.len(), 1);
        assert!(channels.stable.is_empty());
        let added = &core.events_after(0)[events..];
        assert_eq!(added.len(), 1);
        let e = added[0].event();
        assert_eq!((e.kind.as_str(), e.project.as_str()), ("version_declined", "p"));
        assert_eq!(e.who.role, Role::Program);
        let data = json!({"project": "p", "version": "0.1.0", "reason": "broken"});
        assert_eq!(e.data, Some(data));
        Ok(())
    }

    #[test]
    fn replay_after_reopen_equals_the_live_channels_and_skips_other_projects() -> R {
        let (dir, mut core, mut live, first) = setup("replay")?;
        let second = live.publish_green(2).map_err(|e| format!("{e:?}"))?;
        let published = live.clone();
        let mut other = published.clone();
        let (yes, no) = (word(first, true, None), word(second, false, Some("broken")));
        let done = [
            release_version(&mut core, "q", &mut other, Some(&yes), &first),
            release_version(&mut core, "p", &mut live, Some(&yes), &first),
            release_version(&mut core, "p", &mut live, Some(&no), &second),
        ];
        assert!(done.iter().all(Result::is_ok), "{done:?}");
        drop(core);
        let core = Core::open(&dir.join("j.jsonl"))?;
        let mut back = published;
        assert_eq!(replay_releases(&mut back, "p", core.events_after(0)), Ok(()));
        assert_eq!(back, live);
        Ok(())
    }

    #[test]
    fn a_bad_event_is_named_and_leaves_the_channels_unchanged() -> R {
        let unreadable = [
            (RELEASED, json!({})),
            (RELEASED, json!({"version": "one"})),
            (DECLINED, json!({"version": "0.1.0"})),
            (DECLINED, json!({"version": "0.1.0", "reason": 5})),
        ];
        let mut cases: Vec<_> = unreadable.map(|(kind, data)| (kind, data, None)).into();
        let again = json!({"version": "0.1.0"});
        cases.push((RELEASED, again, Some(VersionError::AlreadyStable)));
        for (i, (kind, data, cause)) in cases.into_iter().enumerate() {
            let (_dir, mut core, mut channels, v) = setup(&format!("bad-{i}"))?;
            let published = channels.clone();
            let yes = word(v, true, None);
            let good = release_version(&mut core, "p", &mut channels, Some(&yes), &v);
            assert!(good.is_ok(), "{good:?}");
            let mut bad = draft(kind, Role::Program, None, data);
            bad.project = "p".to_string();
            let seq = core.record(bad)?.event().seq;
            let want = match cause {
                Some(cause) => ReplayError::Refused { seq, cause },
                None => ReplayError::Unreadable { seq },
            };
            let mut back = published.clone();
            assert_eq!(replay_releases(&mut back, "p", core.events_after(0)), Err(want));
            assert_eq!(back, published);
        }
        Ok(())
    }

    #[test]
    fn a_failed_write_leaves_the_channels_as_before() -> R {
        let (_dir, mut core, mut channels, v) = setup("fail")?;
        let mut last = draft("note", Role::Program, None, json!({}));
        last.seq = u64::MAX;
        core.append(last)?;
        let (before, events) = (channels.clone(), core.events_after(0).len());
        let yes = word(v, true, None);
        let outcome = release_version(&mut core, "p", &mut channels, Some(&yes), &v);
        assert!(matches!(outcome, Err(ReleaseError::Core(_))));
        assert_eq!(channels, before);
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }

    #[test]
    fn a_failed_write_of_a_decline_adds_no_correction() -> R {
        let (_dir, mut core, mut channels, v) = setup("fail-decline")?;
        let mut last = draft("note", Role::Program, None, json!({}));
        last.seq = u64::MAX;
        core.append(last)?;
        let (before, events) = (channels.clone(), core.events_after(0).len());
        let no = word(v, false, Some("broken"));
        let outcome = release_version(&mut core, "p", &mut channels, Some(&no), &v);
        assert!(matches!(outcome, Err(ReleaseError::Core(_))));
        assert!(channels.corrections.is_empty());
        assert_eq!(channels, before);
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }
}
