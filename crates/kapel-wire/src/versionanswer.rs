//! The owner's answer on a version releases it or adds a correction plan item (R-081).

use crate::base::draft_in;
use crate::plan::plan_change_event;
use crate::release::{ReleaseAnswer, ReleaseError, release_version};
use crate::versions::{ROLLBACK_ASKED, VersionsError, channels_from_journal, pending_rollbacks};
use kapel_core::core::{Core, CoreError};
use kapel_merge::ownerno::NoOnStable;
use kapel_merge::version::Version;
use kapel_metrics::kind::PLAN_CHANGE;
use kapel_model::Role;
use kapel_reqs::releaselog::latest_version_word;
use kapel_word::Verdict;
use serde_json::json;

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
    /// A no on a stable version while the project has no setting for it: nothing was done.
    NoSetting {
        version: Version,
    },
    /// A no on the latest stable version with the setting rollback: the return to the code of `restored` is
    /// asked; stable changes only after the revert is merged.
    RollbackAsked {
        bad: Version,
        restored: Version,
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

/// Applies the owner's recorded word on `version`: a yes releases it; a no keeps it in fast and adds the
/// correction item with the version as parent (R-081). A no on a stable version follows `on_no` (R-082):
/// without a setting only the event `version_no_setting_missing` is recorded; the rollback asks for the
/// previous stable version when `version` is the latest stable one, and a no while it is pending records
/// nothing. All records of one answer are one batch.
/// Without the word nothing changes and nothing is recorded.
pub fn answer_version(
    core: &mut Core,
    project: &str,
    version: Version,
    on_no: Option<NoOnStable>,
) -> Result<Answered, AnswerVersionError> {
    let mut channels = channels_from_journal(core.events_after(0), project).map_err(AnswerVersionError::Versions)?;
    let was_stable = channels.stable.contains(&version);
    let previous = match channels.stable.as_slice() {
        [.., previous, last] if *last == version => Some(*previous),
        _ => None,
    };
    let asked = pending_rollbacks(core.events_after(0), project).find(|(_, bad)| *bad == version);
    let word = latest_version_word(core.events_after(0), project, version);
    if let Some((restored, bad)) = asked
        && word.is_some_and(|w| w.verdict == Some(Verdict::No))
    {
        return Ok(Answered::RollbackAsked { bad, restored });
    }
    let item = free_item(core, project, version);
    core.batch(|core| {
        let answer = release_version(core, project, &mut channels, &version).map_err(AnswerVersionError::Release)?;
        let reason = match answer {
            ReleaseAnswer::Ready(ready) => return Ok(Answered::Released(ready.version)),
            ReleaseAnswer::Declined { reason, .. } => reason,
        };
        if was_stable {
            let Some(setting) = on_no else {
                let data = json!({"version": version.to_string(), "reason": reason});
                core.record(draft_in(
                    project,
                    "version_no_setting_missing",
                    Role::Program,
                    None,
                    data,
                ))?;
                return Ok(Answered::NoSetting { version });
            };
            if let (Some(restored), NoOnStable::Rollback) = (previous, setting) {
                let data = json!({"bad": version.to_string(), "of": restored.to_string()});
                core.record(draft_in(project, ROLLBACK_ASKED, Role::Program, None, data))?;
                return Ok(Answered::RollbackAsked { bad: version, restored });
            }
        }
        let parent = [version.to_string()];
        core.record(plan_change_event(project, "added", &item, &parent, Role::Program))?;
        Ok(Answered::Corrected { version, item, reason })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::versions::publish_version;
    use crate::word::record_word;
    use kapel_word::{OwnerWord, Subject, WordKind};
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
        let outcome = answer_version(&mut core, "p", v, None);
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
        assert!(matches!(answer_version(&mut core, "p", v, None), Ok(Answered::Released(r)) if r == v));
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!(channels.stable, [v]);
        assert!(plan_events(&core).is_empty());
        Ok(())
    }

    #[test]
    fn no_keeps_the_version_in_fast_and_adds_the_item_with_the_version_as_parent() -> R {
        let (_dir, mut core, v) = setup("no")?;
        say(&mut core, v, Verdict::No, Some("broken"))?;
        let outcome = answer_version(&mut core, "p", v, None);
        let item = "fix-0.1.0".to_string();
        let reason = "broken".to_string();
        assert!(matches!(outcome, Ok(a) if a == Answered::Corrected { version: v, item, reason }));
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!((channels.fast.as_slice(), channels.stable.len()), (&[v][..], 0));
        let want = json!({"change": "added", "item": "fix-0.1.0", "parent": ["0.1.0"]});
        assert_eq!(plan_events(&core), [want]);
        say(&mut core, v, Verdict::No, Some("again"))?;
        let again = answer_version(&mut core, "p", v, None);
        assert!(matches!(again, Ok(Answered::Corrected { item, .. }) if item == "fix-0.1.0-2"));
        Ok(())
    }

    /// Versions 0.1.0 and 0.1.1 are both released; the owner then says no on 0.1.1 and `on_no` is applied.
    fn no_on_second(
        name: &str,
        on_no: Option<NoOnStable>,
    ) -> Result<(Core, Answered, TestDir), Box<dyn std::error::Error>> {
        let (dir, mut core, first) = setup(name)?;
        let second = publish_version(&mut core, "p", "bbb")?;
        for v in [first, second] {
            say(&mut core, v, Verdict::Yes, None)?;
            answer_version(&mut core, "p", v, None).map_err(|e| format!("{e:?}"))?;
        }
        say(&mut core, second, Verdict::No, Some("bad"))?;
        let answer = answer_version(&mut core, "p", second, on_no).map_err(|e| format!("{e:?}"))?;
        Ok((core, answer, dir))
    }

    #[test]
    fn no_on_stable_with_rollback_asks_for_it_once_and_leaves_stable() -> R {
        let (mut core, answer, _dir) = no_on_second("rollback", Some(NoOnStable::Rollback))?;
        let v = |patch| Version {
            major: 0,
            minor: 1,
            patch,
        };
        let want = Answered::RollbackAsked {
            bad: v(1),
            restored: v(0),
        };
        assert_eq!(answer, want);
        say(&mut core, v(1), Verdict::No, Some("still bad"))?;
        let events = core.events_after(0).len();
        let again = answer_version(&mut core, "p", v(1), Some(NoOnStable::Rollback));
        assert!(matches!(again, Ok(a) if a == want));
        assert_eq!(core.events_after(0).len(), events);
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!(channels.stable, [v(0), v(1)]);
        assert!(plan_events(&core).is_empty());
        Ok(())
    }

    #[test]
    fn no_on_stable_with_correction_only_keeps_the_version_and_adds_the_item() -> R {
        let (core, answer, _dir) = no_on_second("correction", Some(NoOnStable::CorrectionOnly))?;
        assert!(matches!(answer, Answered::Corrected { ref item, .. } if item == "fix-0.1.1"));
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!(channels.stable.len(), 2);
        let want = json!({"change": "added", "item": "fix-0.1.1", "parent": ["0.1.1"]});
        assert_eq!(plan_events(&core), [want]);
        Ok(())
    }

    #[test]
    fn no_on_stable_without_a_setting_records_the_missing_setting_only() -> R {
        let (core, answer, _dir) = no_on_second("nosetting", None)?;
        assert!(matches!(answer, Answered::NoSetting { .. }));
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!(channels.stable.len(), 2);
        assert!(plan_events(&core).is_empty());
        let missing = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "version_no_setting_missing");
        assert_eq!(missing.count(), 1);
        Ok(())
    }
}
