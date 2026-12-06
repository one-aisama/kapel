//! The owner's answer on a version releases it or adds a correction plan item (R-081).

use crate::base::draft_in;
use crate::owneritems::{OwnerItem, OwnerItemError, record_owner_item};
use crate::release::{ReleaseAnswer, ReleaseError, release_version};
use crate::versions::{ROLLBACK_ASKED, VersionsError, channels_from_journal, commit_of, pending_rollbacks};
use kapel_core::core::{Core, CoreError};
use kapel_merge::ownerno::NoOnStable;
use kapel_merge::version::Version;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_reqs::releaselog::latest_version_word;
use kapel_reqs::remark::Parent;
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
    Item(OwnerItemError),
    Core(CoreError),
}

impl From<CoreError> for AnswerVersionError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

/// Applies the owner's recorded word on `version`: a yes releases it; a no keeps it in fast and adds the
/// correction item to `plan` in its wave, with the version as parent (R-081). A no on a stable version follows `on_no` (R-082):
/// without a setting only the event `version_no_setting_missing` is recorded; when `version` is the latest
/// stable one, the rollback asks for the latest earlier stable version with another commit (with none, the
/// correction item is added), and a no while it is pending records nothing. All records of one answer are one batch.
/// Without the word nothing changes and nothing is recorded.
pub fn answer_version(
    core: &mut Core,
    plan: &PlanFile,
    project: &str,
    version: Version,
    on_no: Option<NoOnStable>,
) -> Result<Answered, AnswerVersionError> {
    let mut channels = channels_from_journal(core.events_after(0), project).map_err(AnswerVersionError::Versions)?;
    let was_stable = channels.stable.contains(&version);
    let previous = match channels.stable.as_slice() {
        [earlier @ .., last] if *last == version => {
            // A restored version holds the code of an earlier one: returning there would change nothing.
            let commit = |v| commit_of(core.events_after(0), project, v);
            let judged = commit(version);
            earlier.iter().rev().copied().find(|v| commit(*v) != judged)
        }
        _ => None,
    };
    let asked = pending_rollbacks(core.events_after(0), project).find(|(_, bad)| *bad == version);
    let word = latest_version_word(core.events_after(0), project, version);
    if let Some((restored, bad)) = asked
        && word.is_some_and(|w| w.verdict == Some(Verdict::No))
    {
        return Ok(Answered::RollbackAsked { bad, restored });
    }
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
        let (base, title) = (format!("fix-{version}"), format!("Correct version {version}: {reason}"));
        let new = OwnerItem {
            base: &base,
            title: &title,
            view: true,
            parent: Parent::Version(version),
            remarks: &[],
        };
        let added = record_owner_item(core, plan, project, new, Role::Program).map_err(AnswerVersionError::Item)?;
        let item = added.id;
        Ok(Answered::Corrected { version, item, reason })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centerplan::with_cuts;
    use crate::testdir::TestDir;
    use crate::versions::{publish_version, restore_version};
    use crate::word::record_word;
    use kapel_metrics::kind::PLAN_CHANGE;
    use kapel_plan::{Item, parse_plan};
    use kapel_word::{OwnerWord, Subject, WordKind};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A fresh journal with one published version.
    fn setup(name: &str) -> Result<(TestDir, Core, Version), Box<dyn std::error::Error>> {
        let dir = TestDir::new("versionanswer", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let v = publish_version(&mut core, "p", "aaa", &[])?;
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

    fn plan() -> Result<PlanFile, Box<dyn std::error::Error>> {
        parse_plan("wave=3\n").map_err(|e| format!("{e:?}").into())
    }

    /// The correction item of version `number` as the effective plan holds it.
    fn correction(number: &str, reason: &str) -> Item {
        Item {
            id: format!("fix-{number}"),
            title: format!("Correct version {number}: {reason}"),
            parent: vec![format!("version:{number}")],
            wave: 3,
            unclear: false,
            view: true,
        }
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
        let outcome = answer_version(&mut core, &plan()?, "p", v, None);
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
        assert!(matches!(answer_version(&mut core, &plan()?, "p", v, None), Ok(Answered::Released(r)) if r == v));
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!(channels.stable, [v]);
        assert!(plan_events(&core).is_empty());
        Ok(())
    }

    #[test]
    fn no_keeps_the_version_in_fast_and_adds_the_item_with_the_version_as_parent() -> R {
        let (_dir, mut core, v) = setup("no")?;
        say(&mut core, v, Verdict::No, Some("broken"))?;
        let outcome = answer_version(&mut core, &plan()?, "p", v, None);
        let item = "fix-0.1.0".to_string();
        let reason = "broken".to_string();
        assert!(matches!(outcome, Ok(a) if a == Answered::Corrected { version: v, item, reason }));
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!((channels.fast.as_slice(), channels.stable.len()), (&[v][..], 0));
        let first = correction("0.1.0", "broken");
        let view = with_cuts(&plan()?, core.events_after(0), "p");
        assert_eq!(view.items, std::slice::from_ref(&first));
        let other = publish_version(&mut core, "p", "bbb", &[])?;
        say(&mut core, other, Verdict::No, Some("slow"))?;
        let again = answer_version(&mut core, &plan()?, "p", other, None);
        assert!(matches!(again, Ok(Answered::Corrected { item, .. }) if item == "fix-0.1.1"));
        let view = with_cuts(&plan()?, core.events_after(0), "p");
        assert_eq!(view.items, [first, correction("0.1.1", "slow")]);
        Ok(())
    }

    /// Versions 0.1.0 and 0.1.1 are both released; the owner then says no on 0.1.1 and `on_no` is applied.
    fn no_on_second(
        name: &str,
        on_no: Option<NoOnStable>,
    ) -> Result<(Core, Answered, TestDir), Box<dyn std::error::Error>> {
        let (dir, mut core, first) = setup(name)?;
        let second = publish_version(&mut core, "p", "bbb", &[])?;
        for v in [first, second] {
            say(&mut core, v, Verdict::Yes, None)?;
            answer_version(&mut core, &plan()?, "p", v, None).map_err(|e| format!("{e:?}"))?;
        }
        say(&mut core, second, Verdict::No, Some("bad"))?;
        let answer = answer_version(&mut core, &plan()?, "p", second, on_no).map_err(|e| format!("{e:?}"))?;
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
        let again = answer_version(&mut core, &plan()?, "p", v(1), Some(NoOnStable::Rollback));
        assert!(matches!(again, Ok(a) if a == want));
        assert_eq!(core.events_after(0).len(), events);
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!(channels.stable, [v(0), v(1)]);
        assert!(plan_events(&core).is_empty());
        Ok(())
    }

    /// Releases "aaa" and the `later` commits, restores the one before the last in place of the last, and
    /// applies the owner's no on the restored version with the setting rollback.
    fn no_on_restored(name: &str, later: &[&str]) -> Result<Answered, Box<dyn std::error::Error>> {
        let (_dir, mut core, first) = setup(name)?;
        let mut stable = vec![first];
        for commit in later {
            stable.push(publish_version(&mut core, "p", commit, &[])?);
        }
        for v in &stable {
            say(&mut core, *v, Verdict::Yes, None)?;
            answer_version(&mut core, &plan()?, "p", *v, None).map_err(|e| format!("{e:?}"))?;
        }
        let [.., of, bad] = stable[..] else {
            return Err("two versions are needed".into());
        };
        restore_version(&mut core, "p", bad, of)?;
        let restored = Version {
            patch: bad.patch + 1,
            ..bad
        };
        say(&mut core, restored, Verdict::No, Some("bad"))?;
        let answer = answer_version(&mut core, &plan()?, "p", restored, Some(NoOnStable::Rollback));
        Ok(answer.map_err(|e| format!("{e:?}"))?)
    }

    #[test]
    fn no_on_a_restored_version_never_returns_to_the_same_code() -> R {
        let answer = no_on_restored("samecode", &["bbb"])?;
        assert!(matches!(answer, Answered::Corrected { ref item, .. } if item == "fix-0.1.2"));
        Ok(())
    }

    #[test]
    fn no_on_a_restored_version_returns_to_the_latest_other_code() -> R {
        let answer = no_on_restored("othercode", &["bbb", "ddd"])?;
        let v = |patch| Version {
            major: 0,
            minor: 1,
            patch,
        };
        let want = Answered::RollbackAsked {
            bad: v(3),
            restored: v(0),
        };
        assert_eq!(answer, want);
        Ok(())
    }

    #[test]
    fn no_on_stable_with_correction_only_keeps_the_version_and_adds_the_item() -> R {
        let (core, answer, _dir) = no_on_second("correction", Some(NoOnStable::CorrectionOnly))?;
        assert!(matches!(answer, Answered::Corrected { ref item, .. } if item == "fix-0.1.1"));
        let channels = channels_from_journal(core.events_after(0), "p")?;
        assert_eq!(channels.stable.len(), 2);
        let view = with_cuts(&plan()?, core.events_after(0), "p");
        assert_eq!(view.items, [correction("0.1.1", "bad")]);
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
