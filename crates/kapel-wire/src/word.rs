//! Owner words recorded in the journal.

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, KAPEL_WIDE, Recorded};
use kapel_model::Role;
use kapel_word::OwnerWord;

const KIND: &str = "owner_word";

/// The journal event of an owner word; the data is the whole word, so the text stays verbatim.
pub fn word_event(w: &OwnerWord) -> Event {
    let data = serde_json::to_value(w).unwrap_or_default();
    draft_in(KAPEL_WIDE, KIND, Role::Owner, None, data)
}

/// Appends the owner's word to the journal.
pub fn record_word(core: &mut Core, w: &OwnerWord) -> Result<(), CoreError> {
    core.record(word_event(w)).map(drop)
}

/// Every owner word in the events, in order; lines that do not parse are skipped.
pub fn words_from_events(events: &[Recorded]) -> Vec<OwnerWord> {
    events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == KIND)
        .filter_map(|e| serde_json::from_value(e.data.clone()?).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_word::{PlanChange, Subject, Verdict, WordKind};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn word(kind: WordKind, text: &str) -> OwnerWord {
        OwnerWord {
            kind,
            text: text.to_string(),
            subject: Subject {
                project: "kapel".into(),
                target: "v1".into(),
            },
            at_ms: 7,
            verdict: None,
            reason: None,
            plan_change: None,
        }
    }

    fn open(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("word", name)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn version_and_plan_item_words_round_trip() -> R {
        let (_dir, mut core) = open("round")?;
        let mut v = word(WordKind::Version, "No, not this one");
        v.verdict = Some(Verdict::No);
        v.reason = Some("too slow".into());
        let mut p = word(WordKind::PlanItem, "drop it");
        p.plan_change = Some(PlanChange::Withdraw);
        record_word(&mut core, &v)?;
        record_word(&mut core, &p)?;
        let e = core.events_after(0);
        assert_eq!(words_from_events(e), vec![v, p]);
        assert_eq!(e[1].event().who.role, Role::Owner);
        assert_eq!(e[1].event().unit, None);
        let mut words = e.iter().map(Recorded::event).filter(|e| e.kind == KIND);
        assert!(words.all(|e| e.project == KAPEL_WIDE));
        Ok(())
    }

    #[test]
    fn text_with_quotes_and_line_break_is_unchanged() -> R {
        let (_dir, mut core) = open("text")?;
        let w = word(WordKind::View, "He said \"stop\"\nthen left");
        record_word(&mut core, &w)?;
        let back = words_from_events(core.events_after(0));
        assert_eq!(back[0].text, "He said \"stop\"\nthen left");
        Ok(())
    }

    #[test]
    fn other_event_kinds_are_ignored() -> R {
        let (_dir, mut core) = open("other")?;
        let mut other = word_event(&word(WordKind::Stack, "x"));
        other.kind = "note".into();
        core.record(other)?;
        assert!(words_from_events(core.events_after(0)).is_empty());
        Ok(())
    }
}
