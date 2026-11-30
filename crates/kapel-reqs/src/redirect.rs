//! A new view of the owner: the record of the center, and its impact after the yes of the owner (R-046).

use std::collections::HashMap;

use kapel_model::{Role, UnitStatus};
use kapel_plan::PlanFile;
use kapel_word::{OwnerWord, Verdict, WordKind};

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
}

/// Why the impact of a recorded view was not given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unconfirmed {
    NoWord,
    OtherKind,
    OtherProject,
    OtherRecord,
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

/// Gives the impact of `record` only after the owner's yes on it in `project`.
pub fn confirmed_impact(
    record: &ViewRecord,
    project: &str,
    word: Option<&OwnerWord>,
    plan: &PlanFile,
    statuses: &HashMap<String, UnitStatus>,
) -> Result<ConfirmedView, Unconfirmed> {
    let word = word.ok_or(Unconfirmed::NoWord)?;
    if word.kind != WordKind::View {
        return Err(Unconfirmed::OtherKind);
    }
    if word.subject.project != project {
        return Err(Unconfirmed::OtherProject);
    }
    if word.subject.target != record.id {
        return Err(Unconfirmed::OtherRecord);
    }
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

    fn yes() -> OwnerWord {
        OwnerWord {
            kind: WordKind::View,
            text: " yes, that is it\n".into(),
            subject: Subject {
                project: "kapel".into(),
                target: "V-1".into(),
            },
            at_ms: 1,
            verdict: Some(Verdict::Yes),
            reason: None,
            plan_change: None,
        }
    }

    fn confirm(word: Option<&OwnerWord>) -> Result<Result<ConfirmedView, Unconfirmed>, PlanError> {
        let plan = parse_plan(
            "wave = 1\n[[item]]\nid = 'P-1'\ntitle = 't'\nparent = ['R-046']\nwave = 1\n\
             [[unit]]\nid = 'U-1'\nitem = 'P-1'\ntitle = 't'\nfiles = []\nsize = 1\nwhat = 'w'\n",
        )?;
        let record = ViewRecord {
            id: "V-1".into(),
            text: "new view".into(),
            retelling: "retold".into(),
            requirements: vec![46],
        };
        let running = HashMap::from([("U-1".to_string(), UnitStatus::Running)]);
        Ok(confirmed_impact(&record, "kapel", word, &plan, &running))
    }

    #[test]
    fn a_yes_on_the_record_gives_the_record_the_word_and_the_impact() -> Result<(), PlanError> {
        let confirmed = confirm(Some(&yes()))?;
        let given = confirmed.map(|view| (view.record.id, view.word_text, view.impact.in_flight));
        let expected = ("V-1".into(), " yes, that is it\n".into(), vec!["U-1".into()]);
        assert_eq!(given, Ok(expected));
        Ok(())
    }

    #[test]
    fn without_the_yes_on_this_record_there_is_no_impact() -> Result<(), PlanError> {
        assert_eq!(confirm(None)?, Err(Unconfirmed::NoWord));
        let refused = |change: fn(&mut OwnerWord)| {
            let mut word = yes();
            change(&mut word);
            confirm(Some(&word))
        };
        assert_eq!(refused(|w| w.kind = WordKind::Version)?, Err(Unconfirmed::OtherKind));
        assert_eq!(refused(|w| w.verdict = Some(Verdict::No))?, Err(Unconfirmed::VerdictNo));
        assert_eq!(refused(|w| w.verdict = None)?, Err(Unconfirmed::NoVerdict));
        assert_eq!(
            refused(|w| w.subject.project = "other".into())?,
            Err(Unconfirmed::OtherProject)
        );
        assert_eq!(
            refused(|w| w.subject.target = "V-2".into())?,
            Err(Unconfirmed::OtherRecord)
        );
        Ok(())
    }
}
