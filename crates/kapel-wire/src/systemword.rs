//! A cited owner word must be an owner word record in the journal, used once (R-021, R-088).

use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use kapel_word::{OwnerWord, Verdict, WordKind};

/// Why a cited owner word does not allow a change of a system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CitedWordError {
    /// The reference is not `J-<seq>`.
    BadReference,
    /// No owner word record, written by the owner, has this seq.
    NoRecord,
    /// The word is not about a security ban or a security class change.
    WrongKind,
    NotYes,
    /// The word is about another project or another system.
    OtherSubject,
    /// An earlier system change already cites this word.
    AlreadyUsed,
}

/// Accepts the reference only for an unused yes of the owner about this system of this project.
pub fn check_owner_word(
    events: &[Recorded],
    reference: &str,
    project: &str,
    system: &str,
) -> Result<(), CitedWordError> {
    let seq = reference
        .strip_prefix("J-")
        .and_then(|digits| digits.parse::<u64>().ok())
        // One spelling per record, so that the comparison of citations cannot be bypassed.
        .filter(|seq| format!("J-{seq}") == reference)
        .ok_or(CitedWordError::BadReference)?;
    let word = events
        .iter()
        .map(Recorded::event)
        .find(|e| e.seq == seq)
        .and_then(owner_record)
        .ok_or(CitedWordError::NoRecord)?;
    if !matches!(word.kind, WordKind::SecurityBan | WordKind::SecurityClassChange) {
        return Err(CitedWordError::WrongKind);
    }
    if word.verdict != Some(Verdict::Yes) {
        return Err(CitedWordError::NotYes);
    }
    if word.subject.project != project || word.subject.target != system {
        return Err(CitedWordError::OtherSubject);
    }
    let used = events.iter().map(Recorded::event).any(|e| {
        matches!(e.kind.as_str(), "system_created" | "system_changed")
            && e.data
                .as_ref()
                .is_some_and(|data| data["owner_word"].as_str() == Some(reference))
    });
    if used {
        return Err(CitedWordError::AlreadyUsed);
    }
    Ok(())
}

/// The word of an `owner_word` event made in the role of the owner.
fn owner_record(event: &Event) -> Option<OwnerWord> {
    if event.kind != "owner_word" || event.who.role != Role::Owner {
        return None;
    }
    serde_json::from_value(event.data.clone()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::word::word_event;
    use kapel_core::core::Core;
    use kapel_system::record::SystemEvent;
    use kapel_word::Subject;
    use serde_json::json;

    fn word(kind: WordKind, verdict: Option<Verdict>, project: &str, target: &str) -> Event {
        word_event(&OwnerWord {
            kind,
            text: "yes".into(),
            subject: Subject {
                project: project.into(),
                target: target.into(),
            },
            at_ms: 7,
            verdict,
            reason: None,
            plan_change: None,
        })
    }

    fn good() -> Event {
        word(WordKind::SecurityBan, Some(Verdict::Yes), "kapel", "web")
    }

    fn citation(kind: &str, reference: &str) -> Event {
        let event = SystemEvent {
            kind: kind.into(),
            who: good().who,
            package_version: "2".into(),
            data: json!({"system": "web", "owner_word": reference}),
        };
        event.into_event(0, "kapel")
    }

    #[test]
    fn only_an_unused_yes_of_the_owner_about_this_system_is_accepted() -> Result<(), Box<dyn std::error::Error>> {
        use CitedWordError::{AlreadyUsed, BadReference, NoRecord, NotYes, OtherSubject, WrongKind};
        let dir = TestDir::new("systemword", "rows")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut record = |event| core.record(event).map(|recorded| format!("J-{}", recorded.event().seq));
        let yes = Some(Verdict::Yes);
        let ban = WordKind::SecurityBan;
        let (mut by_center, mut note, mut broken) = (good(), good(), good());
        by_center.who.role = Role::Center;
        note.kind = "note".into();
        broken.data = Some(json!({"kind": "security_ban"}));
        let mut rows = vec![
            (record(good())?, Ok(())),
            (
                record(word(WordKind::SecurityClassChange, yes, "kapel", "web"))?,
                Ok(()),
            ),
            (record(by_center)?, Err(NoRecord)),
            (record(note)?, Err(NoRecord)),
            (record(broken)?, Err(NoRecord)),
            ("J-999".to_string(), Err(NoRecord)),
            (record(word(WordKind::Stack, yes, "kapel", "web"))?, Err(WrongKind)),
            (record(word(ban, Some(Verdict::No), "kapel", "web"))?, Err(NotYes)),
            (record(word(ban, None, "kapel", "web"))?, Err(NotYes)),
            (record(word(ban, yes, "other", "web"))?, Err(OtherSubject)),
            (record(word(ban, yes, "kapel", "cli"))?, Err(OtherSubject)),
        ];
        for kind in ["system_created", "system_changed"] {
            let used = record(good())?;
            record(citation(kind, &used))?;
            rows.push((used, Err(AlreadyUsed)));
        }
        for bad in ["", "J-", "7", "j-2", "J-02", "J-+2", " J-2", "J-2 ", "J-x"] {
            rows.push((bad.to_string(), Err(BadReference)));
        }
        for (reference, expected) in rows {
            let got = check_owner_word(core.events_after(0), &reference, "kapel", "web");
            assert_eq!(got, expected, "{reference:?}");
        }
        Ok(())
    }
}
