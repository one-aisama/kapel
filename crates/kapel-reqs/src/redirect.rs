//! A new view of the owner: the record of the center, and its impact after the yes of the owner (R-046).

use std::collections::HashMap;

use kapel_model::{Role, UnitStatus};
use kapel_plan::PlanFile;
use kapel_word::{OwnerWord, Verdict, WordKind};
use sha2::{Digest, Sha256};

use crate::impact::{Impact, impact};

/// Why a new view was not recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotCenter,
    EmptyId,
    EmptyText,
    EmptyRetelling,
    NoRequirements,
}

/// A new view as the center recorded it; only [`ViewRecord::new`] makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewRecord {
    id: String,
    text: String,
    retelling: String,
    requirements: Vec<u16>,
}

impl ViewRecord {
    pub fn new(role: Role, id: &str, text: &str, retelling: &str, requirements: &[u16]) -> Result<Self, Refusal> {
        if role != Role::Center {
            return Err(Refusal::NotCenter);
        }
        let blank = |value: &str| value.trim().is_empty();
        if blank(id) {
            return Err(Refusal::EmptyId);
        }
        if blank(text) {
            return Err(Refusal::EmptyText);
        }
        if blank(retelling) {
            return Err(Refusal::EmptyRetelling);
        }
        if requirements.is_empty() {
            return Err(Refusal::NoRequirements);
        }
        Ok(ViewRecord {
            id: id.into(),
            text: text.into(),
            retelling: retelling.into(),
            requirements: requirements.to_vec(),
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn retelling(&self) -> &str {
        &self.retelling
    }

    pub fn requirements(&self) -> &[u16] {
        &self.requirements
    }

    /// The subject target of the View word on this record: `<id>@<SHA-256 of the
    /// retelling>`, over its bytes as stored (R-046).
    pub fn target(&self) -> String {
        format!("{}@{:x}", self.id, Sha256::digest(&self.retelling))
    }
}

/// Why the impact of a recorded view was not given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unconfirmed {
    /// No View word of this project is on [`ViewRecord::target`]; a word on another
    /// record, the bare id or another retelling under the same id does not count.
    NoWord,
    VerdictNo,
    NoVerdict,
}

/// A view whose retelling the owner confirmed, with what it affects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmedView {
    pub record: ViewRecord,
    /// The text of the owner's yes, verbatim.
    pub word_text: String,
    pub impact: Impact,
}

/// Gives the impact of `record` only while the latest View word of `project` on its
/// current [`ViewRecord::target`] says yes: a later no wins, and a changed retelling
/// needs a new yes. `words` are in journal order, which decides, not `at_ms`; words
/// of another kind, project or target are skipped.
pub fn confirmed_impact(
    record: &ViewRecord,
    project: &str,
    words: &[OwnerWord],
    plan: &PlanFile,
    statuses: &HashMap<String, UnitStatus>,
) -> Result<ConfirmedView, Unconfirmed> {
    let target = record.target();
    let word = words
        .iter()
        .rev()
        .find(|word| word.kind == WordKind::View && word.subject.project == project && word.subject.target == target)
        .ok_or(Unconfirmed::NoWord)?;
    match word.verdict {
        Some(Verdict::Yes) => Ok(ConfirmedView {
            record: record.clone(),
            word_text: word.text.clone(),
            impact: impact(&record.requirements, plan, statuses),
        }),
        Some(Verdict::No) => Err(Unconfirmed::VerdictNo),
        None => Err(Unconfirmed::NoVerdict),
    }
}

#[cfg(test)]
mod tests {
    use kapel_plan::{PlanError, parse_plan};
    use kapel_word::Subject;

    use super::*;

    #[test]
    fn only_the_center_records_a_view() {
        for role in [Role::Executor, Role::Reviewer, Role::Program, Role::Owner] {
            let made = ViewRecord::new(role, "V-1", "new view", "retold", &[46]);
            assert_eq!(made, Err(Refusal::NotCenter));
        }
    }

    #[test]
    fn every_empty_field_is_refused() {
        let make = |id, text, retelling, links| ViewRecord::new(Role::Center, id, text, retelling, links);
        assert_eq!(make(" ", "t", "r", &[1]), Err(Refusal::EmptyId));
        assert_eq!(make("V-1", "", "r", &[1]), Err(Refusal::EmptyText));
        assert_eq!(make("V-1", "t", "\n", &[1]), Err(Refusal::EmptyRetelling));
        assert_eq!(make("V-1", "t", "r", &[]), Err(Refusal::NoRequirements));
    }

    /// The target of the record 'V-1' with the retelling 'retold'.
    const TARGET: &str = "V-1@d0ca31206ccdf02a0ab71ca5393e858d6e79b6e0939e01a27d88880588d8b992";

    fn record(id: &str, retelling: &str) -> ViewRecord {
        ViewRecord {
            id: id.into(),
            text: "new view".into(),
            retelling: retelling.into(),
            requirements: vec![46],
        }
    }

    fn yes() -> OwnerWord {
        OwnerWord {
            kind: WordKind::View,
            text: " yes, that is it\n".into(),
            subject: Subject {
                project: "kapel".into(),
                target: TARGET.into(),
            },
            at_ms: 1,
            verdict: Some(Verdict::Yes),
            reason: None,
            plan_change: None,
        }
    }

    fn confirm(words: &[OwnerWord]) -> Result<Result<ConfirmedView, Unconfirmed>, PlanError> {
        confirm_on(&record("V-1", "retold"), words)
    }

    fn confirm_on(record: &ViewRecord, words: &[OwnerWord]) -> Result<Result<ConfirmedView, Unconfirmed>, PlanError> {
        let plan = parse_plan(
            "wave = 1\n[[item]]\nid = 'P-1'\ntitle = 't'\nparent = ['R-046']\nwave = 1\n\
             [[unit]]\nid = 'U-1'\nitem = 'P-1'\ntitle = 't'\nfiles = []\nsize = 1\nwhat = 'w'\n",
        )?;
        let running = HashMap::from([("U-1".to_string(), UnitStatus::Running)]);
        Ok(confirmed_impact(record, "kapel", words, &plan, &running))
    }

    #[test]
    fn a_yes_on_the_record_gives_the_record_the_word_and_the_impact() -> Result<(), PlanError> {
        let confirmed = confirm(&[yes()])?;
        let given = confirmed.map(|view| (view.record.id, view.word_text, view.impact.in_flight));
        let expected = ("V-1".into(), " yes, that is it\n".into(), vec!["U-1".into()]);
        assert_eq!(given, Ok(expected));
        Ok(())
    }

    fn changed(change: fn(&mut OwnerWord)) -> OwnerWord {
        let mut word = yes();
        change(&mut word);
        word
    }

    #[test]
    fn the_latest_word_on_the_record_decides() -> Result<(), PlanError> {
        let no = changed(|w| w.verdict = Some(Verdict::No));
        assert_eq!(confirm(&[yes(), no.clone()])?, Err(Unconfirmed::VerdictNo));
        let later = changed(|w| {
            w.text = "yes after all".into();
            w.at_ms = 0;
        });
        let given = confirm(&[no, later])?.map(|view| view.word_text);
        assert_eq!(given, Ok("yes after all".into()));
        let silent = changed(|w| w.verdict = None);
        assert_eq!(confirm(&[yes(), silent])?, Err(Unconfirmed::NoVerdict));
        Ok(())
    }

    #[test]
    fn unrelated_words_are_skipped() -> Result<(), PlanError> {
        let changes: [fn(&mut OwnerWord); 5] = [
            |w| w.kind = WordKind::Version,
            |w| w.subject.project = "other".into(),
            |w| w.subject.target = "V-1".into(),
            |w| w.subject.target = w.subject.target.replace("V-1@", "V-2@"),
            |w| w.subject.target = record("V-1", "older").target(),
        ];
        let unrelated = changes.map(changed);
        assert_eq!(confirm(&unrelated)?, Err(Unconfirmed::NoWord));
        assert_eq!(confirm(&[])?, Err(Unconfirmed::NoWord));
        for mut word in unrelated {
            word.verdict = Some(Verdict::No);
            assert!(confirm(&[yes(), word])?.is_ok());
        }
        Ok(())
    }

    #[test]
    fn the_target_is_the_id_and_the_digest_of_the_retelling() {
        assert_eq!(record("V-1", "retold").target(), TARGET);
    }

    #[test]
    fn a_changed_retelling_needs_a_new_yes() -> Result<(), PlanError> {
        let old = yes();
        assert!(confirm_on(&record("V-1", "retold"), std::slice::from_ref(&old))?.is_ok());
        for retelling in ["retold anew", "retold\n"] {
            let changed = record("V-1", retelling);
            assert_eq!(
                confirm_on(&changed, std::slice::from_ref(&old))?,
                Err(Unconfirmed::NoWord)
            );
            let mut new = yes();
            new.subject.target = changed.target();
            assert!(confirm_on(&changed, &[old.clone(), new])?.is_ok());
        }
        Ok(())
    }
}
