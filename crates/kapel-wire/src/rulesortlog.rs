//! Journal of the sorting of old rules and of the removal of outdated ones (R-114, R-085).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_model::Role;
use kapel_project::rulesort::Place;
use kapel_word::{OwnerWord, Verdict, WordKind};
use serde_json::json;
use sha2::{Digest, Sha256};

/// Why an outdated rule was not removed.
#[derive(Debug, thiserror::Error)]
pub enum RemoveError {
    #[error("rule {0} is not outdated")]
    NotOutdated(String),
    #[error("rule {0} carries the owner's view: removing it needs the owner's word")]
    NeedsWord(String),
    #[error(transparent)]
    Core(#[from] CoreError),
}

/// Records one `rule_sorted` event per rule with its place and the hash of its id.
pub fn record_sorting(core: &mut Core, project: &str, sorted: &[(String, Place)]) -> Result<(), CoreError> {
    for (rule, place) in sorted {
        let text_hash = format!("{:x}", Sha256::digest(rule));
        let data = json!({"rule": rule, "place": format!("{place:?}"), "text_hash": text_hash});
        core.record(draft_in(project, "rule_sorted", Role::Program, None, data))?;
    }
    Ok(())
}

/// Removes an outdated rule: it passes if removable without a word, else only with a view word of the
/// owner on the rule that is not No. Records `rule_removed`.
pub fn remove_outdated(
    core: &mut Core,
    project: &str,
    rule: &str,
    place: &Place,
    word: Option<&OwnerWord>,
) -> Result<(), RemoveError> {
    let Place::Outdated { removable_without_word } = place else {
        return Err(RemoveError::NotOutdated(rule.to_string()));
    };
    let said = word.is_some_and(|w| {
        w.kind == WordKind::View
            && w.subject.project == project
            && w.subject.target == rule
            && w.verdict != Some(Verdict::No)
    });
    if !removable_without_word && !said {
        return Err(RemoveError::NeedsWord(rule.to_string()));
    }
    let data = json!({"rule": rule});
    core.record(draft_in(project, "rule_removed", Role::Program, None, data))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_word::Subject;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn view(verdict: Option<Verdict>) -> OwnerWord {
        OwnerWord {
            kind: WordKind::View,
            text: "keep it".into(),
            subject: Subject {
                project: "p".into(),
                target: "r1".into(),
            },
            at_ms: 1,
            verdict,
            reason: None,
            plan_change: None,
        }
    }

    #[test]
    fn rule_with_view_needs_a_word_and_one_without_does_not() -> R {
        let dir = TestDir::new("rulesort", "remove")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let held = Place::Outdated {
            removable_without_word: false,
        };
        let free = Place::Outdated {
            removable_without_word: true,
        };
        assert!(matches!(
            remove_outdated(&mut core, "p", "r1", &held, None),
            Err(RemoveError::NeedsWord(rule)) if rule == "r1"
        ));
        let no = view(Some(Verdict::No));
        assert!(remove_outdated(&mut core, "p", "r1", &held, Some(&no)).is_err());
        remove_outdated(&mut core, "p", "r1", &held, Some(&view(None)))?;
        remove_outdated(&mut core, "p", "r2", &free, None)?;
        assert!(remove_outdated(&mut core, "p", "r3", &Place::Core, None).is_err());
        let removed = core.events_after(0).iter().filter(|e| e.event().kind == "rule_removed");
        assert_eq!(removed.count(), 2);
        Ok(())
    }

    #[test]
    fn sorting_records_one_event_per_rule() -> R {
        let dir = TestDir::new("rulesort", "sorting")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_sorting(
            &mut core,
            "p",
            &[("r1".into(), Place::Guard), ("r2".into(), Place::Skill)],
        )?;
        let events = core.events_after(0);
        let events: Vec<_> = events.iter().filter(|e| e.event().kind == "rule_sorted").collect();
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[1].event().data.as_ref().map(|d| d["place"].clone()),
            Some(json!("Skill"))
        );
        Ok(())
    }
}
