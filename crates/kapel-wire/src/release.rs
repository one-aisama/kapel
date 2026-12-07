//! A version moving to stable is recorded in the journal (R-042).

use crate::base::draft_in;
use crate::versions::{RESTORED, take_out_bad};
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_merge::version::{Channels, ReleaseEvent, Version, VersionError, Word};
use kapel_model::Role;
use kapel_project::baselinelog;
use kapel_reqs::ready::{NotReady, Ready, ready_on};
use kapel_reqs::releaselog::latest_version_word;
use kapel_word::Verdict;
use serde_json::{Value, json};

const RELEASED: &str = "version_released";
const DECLINED: &str = "version_declined";

/// Why a release was not made.
#[derive(Debug)]
pub enum ReleaseError {
    Refused(VersionError),
    Core(CoreError),
    /// The owner's latest word on the version says neither yes nor no.
    NoVerdict,
    /// Every word on the version stands before a release or a decline of it.
    WordUsed,
    /// The release was recorded, yet the journal does not show the version as ready.
    NotReady(NotReady),
}

impl From<NotReady> for ReleaseError {
    fn from(e: NotReady) -> Self {
        Self::NotReady(e)
    }
}

/// What the release path answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseAnswer {
    /// The version was released: it is ready, on the owner's word.
    Ready(Ready),
    Declined {
        version: Version,
        reason: String,
    },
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
    /// The owner's latest word on the version before the release record is not a yes.
    #[error("release event {seq} has no yes of the owner before it")]
    NoOwnerYes { seq: u64 },
}

/// The owner's word on the version that no release record of it has used yet.
fn unused_word(events: &[Recorded], project: &str, version: Version) -> Result<Word, ReleaseError> {
    let target = version.to_string();
    let after_last_use = events.iter().rposition(|r| {
        let e = r.event();
        let recorded = e.data.as_ref().and_then(|data| data.get("version"));
        (e.kind == RELEASED || e.kind == DECLINED)
            && e.project == project
            && recorded.and_then(Value::as_str) == Some(&target)
    });
    let (used, unused) = events.split_at(after_last_use.map_or(0, |at| at + 1));
    let Some(said) = latest_version_word(unused, project, version) else {
        return Err(match latest_version_word(used, project, version) {
            Some(_) => ReleaseError::WordUsed,
            None => VersionError::NoWord.into(),
        });
    };
    Ok(Word {
        version,
        approved: said.verdict.ok_or(ReleaseError::NoVerdict)? == Verdict::Yes,
        reason: said.reason,
    })
}

/// Applies the owner's word in the journal to a copy of the channels and appends `version_released` or
/// `version_declined` (R-042, R-099).
/// Journal first: the channels change only after the write succeeded.
/// A refusal changes and records nothing.
pub fn release_version(
    core: &mut Core,
    project: &str,
    channels: &mut Channels,
    version: &Version,
) -> Result<ReleaseAnswer, ReleaseError> {
    let mut next = channels.clone();
    let word = unused_word(core.events_after(0), project, *version)?;
    let outcome = next.release(Some(&word), version)?;
    let (kind, data) = match &outcome {
        ReleaseEvent::Released { version } => {
            let mut data = json!({"project": project, "version": version.to_string()});
            if let Some(number) = baselinelog::current(project, core.events_after(0)) {
                data["baseline"] = json!(number);
            }
            (RELEASED, data)
        }
        ReleaseEvent::Declined { version, reason } => (
            DECLINED,
            json!({"project": project, "version": version.to_string(), "reason": reason}),
        ),
    };
    core.record(draft_in(project, kind, Role::Program, None, data))?;
    *channels = next;
    Ok(match outcome {
        ReleaseEvent::Released { version } => ReleaseAnswer::Ready(version_ready(core, project, version)?),
        ReleaseEvent::Declined { version, reason } => ReleaseAnswer::Declined { version, reason },
    })
}

/// Says from the journal as it is now whether the version is ready, so a later no is seen (R-042).
/// A release made on an older baseline of the requirements is not ready (R-028).
pub fn version_ready(core: &Core, project: &str, version: Version) -> Result<Ready, NotReady> {
    let events = core.events_after(0);
    ready_on(version, project, events, baselinelog::current(project, events))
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
/// A release needs the owner's latest word on its version before it to say yes (R-042, R-021).
pub fn replay_releases(channels: &mut Channels, project: &str, events: &[Recorded]) -> Result<(), ReplayError> {
    let mut next = channels.clone();
    let records = events.iter().map(Recorded::event).enumerate();
    for (at, e) in records.filter(|(_, e)| e.project == project) {
        let approved = match e.kind.as_str() {
            RELEASED => true,
            DECLINED => false,
            // A restore takes its bad version out of stable, so a new yes can release it again.
            RESTORED => {
                take_out_bad(&mut next.stable, e).ok_or(ReplayError::Unreadable { seq: e.seq })?;
                continue;
            }
            _ => continue,
        };
        let seq = e.seq;
        let word = recorded_word(approved, e.data.as_ref()).ok_or(ReplayError::Unreadable { seq })?;
        if approved {
            // Words name no project on their event, so the whole journal before the record is read.
            let before = events.get(..at).unwrap_or_default();
            let said = latest_version_word(before, project, word.version);
            if said.and_then(|w| w.verdict) != Some(Verdict::Yes) {
                return Err(ReplayError::NoOwnerYes { seq });
            }
        }
        next.release(Some(&word), &word.version)
            .map_err(|cause| ReplayError::Refused { seq, cause })?;
    }
    *channels = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use crate::word::record_word;
    use kapel_env::package::{Package, Version as PackageVersion};
    use kapel_project::card::{ProjectCard, ProjectKind, Registration};
    use kapel_project::registry::registration_event;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use kapel_word::{OwnerWord, Subject, WordKind};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A fresh journal and channels with one version in the fast channel.
    fn setup(name: &str) -> Result<(TestDir, Core, Channels, Version), Box<dyn std::error::Error>> {
        let dir = TestDir::new("release", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        let mut channels = Channels::default();
        let version = channels.publish_green(1).map_err(|e| format!("{e:?}"))?;
        Ok((dir, core, channels, version))
    }

    /// Writes the owner's word on a version to the journal.
    fn say(
        core: &mut Core,
        project: &str,
        v: Version,
        text: &str,
        verdict: Option<Verdict>,
        reason: Option<&str>,
    ) -> R {
        let word = OwnerWord {
            kind: WordKind::Version,
            text: text.to_string(),
            subject: Subject {
                project: project.to_string(),
                target: v.to_string(),
            },
            at_ms: 7,
            verdict,
            reason: reason.map(String::from),
            plan_change: None,
        };
        Ok(record_word(core, &word)?)
    }

    /// Registers the new project "p" and runs its steps up to the base version with baseline 1.
    fn base_baseline(core: &mut Core) -> R {
        let card = ProjectCard {
            number: 1,
            name: "p".into(),
            kind: ProjectKind::New,
            package: PackageVersion(1),
        };
        let package = Package {
            version: PackageVersion(1),
            elements: vec![],
            docs: vec![],
        };
        let program = draft_in("p", "x", Role::Program, None, json!({})).who;
        core.record(registration_event(&Registration { card, package }, program.clone())?)?;
        let steps = [
            Step::Description,
            Step::Principles,
            Step::Requirements,
            Step::ViewConfirmation,
        ];
        for step in steps {
            core.record(step_event("p", step, program.clone()))?;
        }
        let data = json!({"step": Step::BaseVersion, "baseline": 1});
        core.record(draft_in("p", "project_step_done", Role::Program, None, data))?;
        Ok(())
    }

    #[test]
    fn a_release_keeps_its_baseline_and_a_newer_baseline_makes_it_not_ready() -> R {
        let (_dir, mut core, mut channels, v) = setup("baseline")?;
        base_baseline(&mut core)?;
        say(&mut core, "p", v, "yes", Some(Verdict::Yes), None)?;
        let outcome = release_version(&mut core, "p", &mut channels, &v);
        assert!(matches!(outcome, Ok(ReleaseAnswer::Ready(_))));
        let released = core
            .events_after(0)
            .iter()
            .map(|r| r.event())
            .find(|e| e.kind == RELEASED);
        let data = released.and_then(|e| e.data.as_ref());
        assert_eq!(data.and_then(|d| d.get("baseline")), Some(&json!(1)));
        assert!(version_ready(&core, "p", v).is_ok());
        let made = json!({"number": 2, "requirements_sha256": "b", "what": "w", "why": "y"});
        core.record(draft_in("p", "baseline_made", Role::Program, None, made))?;
        assert_eq!(version_ready(&core, "p", v), Err(NotReady::OldBaseline));
        Ok(())
    }

    #[test]
    fn a_released_version_is_read_back_after_reopen() -> R {
        let (dir, mut core, mut channels, v) = setup("released")?;
        say(&mut core, "p", v, "yes", Some(Verdict::Yes), None)?;
        let before = core.events_after(0).len() as u64;
        let outcome = release_version(&mut core, "p", &mut channels, &v);
        assert!(matches!(outcome, Ok(ReleaseAnswer::Ready(r)) if r.version == v));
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
    fn a_release_answers_ready_and_a_later_no_is_seen() -> R {
        let (_dir, mut core, mut channels, v) = setup("ready")?;
        say(&mut core, "p", v, "not yet", Some(Verdict::No), Some("slow"))?;
        say(&mut core, "p", v, "release it", Some(Verdict::Yes), None)?;
        assert_eq!(version_ready(&core, "p", v), Err(NotReady::NotStable));
        let Ok(ReleaseAnswer::Ready(answer)) = release_version(&mut core, "p", &mut channels, &v) else {
            return Err("the release did not answer ready".into());
        };
        assert_eq!((answer.version, answer.word.text.as_str()), (v, "release it"));
        assert_eq!(version_ready(&core, "p", v), Ok(answer.clone()));
        say(&mut core, "p", v, "still good", Some(Verdict::Yes), None)?;
        assert_eq!(version_ready(&core, "p", v), Ok(answer));
        say(&mut core, "p", v, "stop", Some(Verdict::No), Some("broken"))?;
        assert_eq!(version_ready(&core, "p", v), Err(NotReady::VerdictNo));
        Ok(())
    }

    #[test]
    fn without_a_word_nothing_changes_and_nothing_is_recorded() -> R {
        let (_dir, mut core, mut channels, v) = setup("refused")?;
        say(&mut core, "q", v, "yes", Some(Verdict::Yes), None)?;
        let later = Version {
            patch: v.patch + 1,
            ..v
        };
        say(&mut core, "p", later, "yes", Some(Verdict::Yes), None)?;
        let (before, events) = (channels.clone(), core.events_after(0).len());
        let outcome = release_version(&mut core, "p", &mut channels, &v);
        assert!(matches!(outcome, Err(ReleaseError::Refused(VersionError::NoWord))));
        assert_eq!(channels, before);
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }

    #[test]
    fn a_word_without_a_verdict_releases_and_records_nothing() -> R {
        let (_dir, mut core, mut channels, v) = setup("no-verdict")?;
        say(&mut core, "p", v, "yes", Some(Verdict::Yes), None)?;
        say(&mut core, "p", v, "silent", None, None)?;
        let (before, events) = (channels.clone(), core.events_after(0).len());
        let outcome = release_version(&mut core, "p", &mut channels, &v);
        assert!(matches!(outcome, Err(ReleaseError::NoVerdict)));
        assert_eq!(channels, before);
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }

    #[test]
    fn a_declined_answer_keeps_the_correction_and_records_it() -> R {
        let (_dir, mut core, mut channels, v) = setup("declined")?;
        say(&mut core, "p", v, "no", Some(Verdict::No), Some("broken"))?;
        let events = core.events_after(0).len();
        let outcome = release_version(&mut core, "p", &mut channels, &v);
        let declined = ReleaseAnswer::Declined {
            version: v,
            reason: "broken".to_string(),
        };
        assert!(matches!(outcome, Ok(answer) if answer == declined));
        assert_eq!(channels.corrections.len(), 1);
        assert!(channels.stable.is_empty());
        let added = &core.events_after(0)[events..];
        assert_eq!(added.len(), 1);
        let e = added[0].event();
        assert_eq!((e.kind.as_str(), e.project.as_str()), ("version_declined", "p"));
        assert_eq!(e.who.role, Role::Program);
        let data = json!({"project": "p", "version": "0.1.0", "reason": "broken"});
        assert_eq!(e.data, Some(data));
        let again = release_version(&mut core, "p", &mut channels, &v);
        assert!(matches!(again, Err(ReleaseError::WordUsed)));
        assert_eq!(channels.corrections.len(), 1);
        assert_eq!(core.events_after(0).len(), events + 1);
        say(&mut core, "p", v, "yes", Some(Verdict::Yes), None)?;
        let outcome = release_version(&mut core, "p", &mut channels, &v);
        assert!(matches!(outcome, Ok(ReleaseAnswer::Ready(_))));
        assert_eq!(channels.stable, [v]);
        Ok(())
    }

    #[test]
    fn replay_after_reopen_equals_the_live_channels_and_skips_other_projects() -> R {
        let (dir, mut core, mut live, first) = setup("replay")?;
        let second = live.publish_green(2).map_err(|e| format!("{e:?}"))?;
        let published = live.clone();
        let mut other = published.clone();
        say(&mut core, "q", first, "yes", Some(Verdict::Yes), None)?;
        say(&mut core, "p", first, "yes", Some(Verdict::Yes), None)?;
        say(&mut core, "p", second, "no", Some(Verdict::No), Some("broken"))?;
        let done = [
            release_version(&mut core, "q", &mut other, &first),
            release_version(&mut core, "p", &mut live, &first),
            release_version(&mut core, "p", &mut live, &second),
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
            say(&mut core, "p", v, "yes", Some(Verdict::Yes), None)?;
            let good = release_version(&mut core, "p", &mut channels, &v);
            assert!(good.is_ok(), "{good:?}");
            let mut bad = draft_in("kapel", kind, Role::Program, None, data);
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
    fn a_release_record_without_a_yes_before_it_is_a_violation() -> R {
        const YES: Option<Verdict> = Some(Verdict::Yes);
        const NO: Option<Verdict> = Some(Verdict::No);
        // The words before the bad record and after it: project, whether on the next patch, verdict.
        type Words = &'static [(&'static str, bool, Option<Verdict>)];
        let cases: [(Words, Words); 6] = [
            (&[], &[]),
            (&[], &[("p", false, YES)]),
            (&[("p", false, YES), ("p", false, NO)], &[]),
            (&[("p", false, YES), ("p", false, None)], &[]),
            (&[("q", false, YES)], &[]),
            (&[("p", true, YES)], &[]),
        ];
        for (i, (before, after)) in cases.into_iter().enumerate() {
            let (_dir, mut core, mut channels, good) = setup(&format!("no-yes-{i}"))?;
            let v = channels.publish_green(2).map_err(|e| format!("{e:?}"))?;
            let published = channels.clone();
            say(&mut core, "p", good, "yes", YES, None)?;
            let released = release_version(&mut core, "p", &mut channels, &good);
            assert!(released.is_ok(), "{released:?}");
            let tell = |core: &mut Core, words: Words| -> R {
                for &(project, next_patch, verdict) in words {
                    let patch = v.patch + u32::from(next_patch);
                    let reason = (verdict == NO).then_some("broken");
                    say(core, project, Version { patch, ..v }, "word", verdict, reason)?;
                }
                Ok(())
            };
            tell(&mut core, before)?;
            let data = json!({"project": "p", "version": v.to_string()});
            let mut bad = draft_in("kapel", RELEASED, Role::Program, None, data);
            bad.project = "p".to_string();
            let seq = core.record(bad)?.event().seq;
            tell(&mut core, after)?;
            let mut back = published.clone();
            let outcome = replay_releases(&mut back, "p", core.events_after(0));
            assert_eq!(outcome, Err(ReplayError::NoOwnerYes { seq }), "case {i}");
            assert_eq!(back, published, "case {i}");
        }
        Ok(())
    }

    #[test]
    fn a_failed_write_leaves_the_channels_as_before() -> R {
        let (_dir, mut core, mut channels, v) = setup("fail")?;
        say(&mut core, "p", v, "yes", Some(Verdict::Yes), None)?;
        let mut last = draft_in("kapel", "note", Role::Program, None, json!({}));
        last.seq = u64::MAX;
        core.append(last)?;
        let (before, events) = (channels.clone(), core.events_after(0).len());
        let outcome = release_version(&mut core, "p", &mut channels, &v);
        assert!(matches!(outcome, Err(ReleaseError::Core(_))));
        assert_eq!(channels, before);
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }

    #[test]
    fn a_failed_write_of_a_decline_adds_no_correction() -> R {
        let (_dir, mut core, mut channels, v) = setup("fail-decline")?;
        say(&mut core, "p", v, "no", Some(Verdict::No), Some("broken"))?;
        let mut last = draft_in("kapel", "note", Role::Program, None, json!({}));
        last.seq = u64::MAX;
        core.append(last)?;
        let (before, events) = (channels.clone(), core.events_after(0).len());
        let outcome = release_version(&mut core, "p", &mut channels, &v);
        assert!(matches!(outcome, Err(ReleaseError::Core(_))));
        assert!(channels.corrections.is_empty());
        assert_eq!(channels, before);
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }
}
