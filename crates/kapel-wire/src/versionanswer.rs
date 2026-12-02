//! The owner's answer on a version releases it or adds a correction plan item (R-081).

use crate::plan::plan_change_event;
use crate::release::{ReleaseAnswer, ReleaseError, release_version};
use crate::versions::{VersionsError, channels_from_journal};
use kapel_core::core::{Core, CoreError};
use kapel_merge::version::Version;
use kapel_metrics::kind::PLAN_CHANGE;
use kapel_model::Role;

/// What the owner's answer did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answered {
    Released(Version),
    /// A no on a version that was not stable: the correction item `item` has the version as parent.
    Corrected {
        version: Version,
        item: String,
        reason: String,
    },
    /// A no on a version that already was stable; nothing more is done here.
    DeclinedStable {
        version: Version,
        reason: String,
    },
}

/// Why the answer was not applied; nothing is recorded then.
#[derive(Debug)]
pub enum AnswerVersionError {
    Versions(VersionsError),
    Release(ReleaseError),
    Core(CoreError),
}

impl From<CoreError> for AnswerVersionError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

/// The first of `fix-<version>`, `fix-<version>-2`, ... that no plan change of the project added yet.
fn free_item(core: &Core, project: &str, version: Version) -> String {
    let added = |item: &str| {
        core.events_after(0).iter().map(|r| r.event()).any(|e| {
            let data = e.data.as_ref();
            let same = data.and_then(|d| d.get("item")).and_then(|i| i.as_str()) == Some(item);
            e.kind == PLAN_CHANGE && e.project == project && same
        })
    };
    let base = format!("fix-{version}");
    let mut item = base.clone();
    for n in 2.. {
        if !added(&item) {
            break;
        }
        item = format!("{base}-{n}");
    }
    item
}

/// Applies the owner's recorded word on `version`: a yes releases it; a no keeps it in fast and, if it
/// was not stable, adds the correction item with the version as parent, in the same batch as the release
/// record (R-081). Without the word nothing changes and nothing is recorded.
pub fn answer_version(core: &mut Core, project: &str, version: Version) -> Result<Answered, AnswerVersionError> {
    let mut channels = channels_from_journal(core.events_after(0), project).map_err(AnswerVersionError::Versions)?;
    let was_stable = channels.stable.contains(&version);
    let item = free_item(core, project, version);
    let answer = core.batch(|core| {
        let answer = release_version(core, project, &mut channels, &version).map_err(AnswerVersionError::Release)?;
        if matches!(answer, ReleaseAnswer::Declined { .. }) && !was_stable {
            let parent = [version.to_string()];
            core.record(plan_change_event(project, "added", &item, &parent, Role::Program))?;
        }
        Ok::<_, AnswerVersionError>(answer)
    })?;
    Ok(match answer {
        ReleaseAnswer::Ready(ready) => Answered::Released(ready.version),
        ReleaseAnswer::Declined { version, reason } if was_stable => Answered::DeclinedStable { version, reason },
        ReleaseAnswer::Declined { version, reason } => Answered::Corrected { version, item, reason },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::versions::publish_version;
    use crate::word::record_word;
    use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A fresh journal with one published version.
    fn setup(name: &str) -> Result<(TestDir, Core, Version), Box<dyn std::error::Error>> {
        let dir = TestDir::new("versionanswer", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let v = publish_version(&mut core, "p", "aaa")?;
        Ok((dir, core, v))
    }

    fn say(core: &mut Core, v: Version, verdict: Verdict, reason: Option<&str>) -> R {
        let subject = Subject {
            project: "p".to_string(),
            target: v.to_string(),
        };
        let (kind, text, at_ms) = (WordKind::Version, "word".to_string(), 7);
        let (verdict, reason) = (Some(verdict), reason.map(String::from));
        let word = OwnerWord {
            kind,
            text,
            subject,
            at_ms,
            verdict,
            reason,
            plan_change: None,
        };
        Ok(record_word(core, &word)?)
    }

    fn plan_events(core: &Core) -> Vec<serde_json::Value> {
        let all = core.events_after(0).iter().map(|r| r.event());
        all.filter(|e| e.kind == PLAN_CHANGE)
            .filter_map(|e| e.data.clone())
            .collect()
    }

    #[test]
    fn no_word_is_refused_and_records_nothing() -> R {
        let (_dir, mut core, v) = setup("noword")?;
        let events = core.events_after(0).len();
        let outcome = answer_version(&mut core, "p", v);
        assert!(matches!(
            outcome,
            Err(AnswerVersionError::Release(ReleaseError::Refused(_)))
        ));
        assert_eq!(core.events_after(0).len(), events);
        Ok(())
    }

    #[test]
    fn yes_releases() -> R {
        let (_dir, mut core, v) = setup("yes")?;
        say(&mut core, v, Verdict::Yes, None)?;
        assert!(matches!(answer_version(&mut core, "p", v), Ok(Answered::Released(r)) if r == v));
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!(channels.stable, [v]);
        assert!(plan_events(&core).is_empty());
        Ok(())
    }

    #[test]
    fn no_keeps_the_version_in_fast_and_adds_the_item_with_the_version_as_parent() -> R {
        let (_dir, mut core, v) = setup("no")?;
        say(&mut core, v, Verdict::No, Some("broken"))?;
        let outcome = answer_version(&mut core, "p", v);
        let item = "fix-0.1.0".to_string();
        let reason = "broken".to_string();
        assert!(matches!(outcome, Ok(a) if a == Answered::Corrected { version: v, item, reason }));
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!((channels.fast.as_slice(), channels.stable.len()), (&[v][..], 0));
        let want = json!({"change": "added", "item": "fix-0.1.0", "parent": ["0.1.0"]});
        assert_eq!(plan_events(&core), [want]);
        say(&mut core, v, Verdict::No, Some("again"))?;
        let again = answer_version(&mut core, "p", v);
        assert!(matches!(again, Ok(Answered::Corrected { item, .. }) if item == "fix-0.1.0-2"));
        Ok(())
    }
}
