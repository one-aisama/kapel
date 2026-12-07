//! The owner's word: ten kinds and the verbatim word record (R-020).

use crate::authority::RecordError;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Kind of the owner's word; closed list of 10.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WordKind {
    Version,
    View,
    /// Withdraw, override or defer a plan item.
    PlanItem,
    Stack,
    /// Loosening or switching off a security element.
    SecurityBan,
    /// Moving a security element to class quality.
    SecurityClassChange,
    /// Answer to a permission request of class "security" (R-006).
    PermissionAnswer,
    CenterAnswer,
    ProjectWeight,
    /// Admission of projects to a device.
    DeviceAdmission,
}

impl WordKind {
    /// All kinds, in a fixed order.
    pub fn all() -> [WordKind; 10] {
        [
            Self::Version,
            Self::View,
            Self::PlanItem,
            Self::Stack,
            Self::SecurityBan,
            Self::SecurityClassChange,
            Self::PermissionAnswer,
            Self::CenterAnswer,
            Self::ProjectWeight,
            Self::DeviceAdmission,
        ]
    }

    /// Short English label for display; translations live in `locales/`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Version => "version",
            Self::View => "view",
            Self::PlanItem => "plan item",
            Self::Stack => "stack",
            Self::SecurityBan => "security ban",
            Self::SecurityClassChange => "security class change",
            Self::PermissionAnswer => "permission answer",
            Self::CenterAnswer => "center answer",
            Self::ProjectWeight => "project weight",
            Self::DeviceAdmission => "device admission",
        }
    }

    /// Machine name; equals the serde name.
    pub fn machine_name(self) -> &'static str {
        match self {
            Self::Version => "version",
            Self::View => "view",
            Self::PlanItem => "plan_item",
            Self::Stack => "stack",
            Self::SecurityBan => "security_ban",
            Self::SecurityClassChange => "security_class_change",
            Self::PermissionAnswer => "permission_answer",
            Self::CenterAnswer => "center_answer",
            Self::ProjectWeight => "project_weight",
            Self::DeviceAdmission => "device_admission",
        }
    }
}

/// Yes or no of the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Yes,
    No,
}

/// How a plan item word changes the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanChange {
    Withdraw,
    Override,
    Defer,
}

/// What the word relates to (a unit, version or inbox item id).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    pub project: String,
    pub target: String,
}

/// One record of the owner's word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerWord {
    pub kind: WordKind,
    pub text: String,
    pub subject: Subject,
    pub at_ms: u64,
    pub verdict: Option<Verdict>,
    pub reason: Option<String>,
    /// Set exactly for `PlanItem` words.
    pub plan_change: Option<PlanChange>,
}

/// Why a word was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordError {
    EmptyText,
    EmptySubject,
    VersionNoWithoutReason,
    PlanChangeMissing,
    PlanChangeNotAllowed,
}

impl fmt::Display for WordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyText => "the word has no text",
            Self::EmptySubject => "the word names no project or no target",
            Self::VersionNoWithoutReason => "a no to a version needs a reason",
            Self::PlanChangeMissing => "a word on a plan item must say what changes",
            Self::PlanChangeNotAllowed => "only a word on a plan item may change the plan",
        })
    }
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOwnerAction => f.write_str("only the owner may give this word"),
            Self::Word(e) => e.fmt(f),
        }
    }
}

impl OwnerWord {
    /// Builds a word; `at_ms` comes from the caller. The text is kept verbatim.
    pub fn new(
        kind: WordKind,
        text: String,
        subject: Subject,
        at_ms: u64,
        verdict: Option<Verdict>,
        reason: Option<String>,
        plan_change: Option<PlanChange>,
    ) -> Result<OwnerWord, WordError> {
        if text.trim().is_empty() {
            return Err(WordError::EmptyText);
        }
        if subject.project.is_empty() || subject.target.is_empty() {
            return Err(WordError::EmptySubject);
        }
        let reasoned = reason.as_deref().is_some_and(|r| !r.trim().is_empty());
        if kind == WordKind::Version && verdict == Some(Verdict::No) && !reasoned {
            return Err(WordError::VersionNoWithoutReason);
        }
        match (kind == WordKind::PlanItem, plan_change.is_some()) {
            (true, false) => return Err(WordError::PlanChangeMissing),
            (false, true) => return Err(WordError::PlanChangeNotAllowed),
            _ => {}
        }
        Ok(OwnerWord {
            kind,
            text,
            subject,
            at_ms,
            verdict,
            reason,
            plan_change,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subj() -> Subject {
        Subject {
            project: "p".into(),
            target: "t".into(),
        }
    }

    fn word(kind: WordKind, text: &str, v: Option<Verdict>, r: Option<&str>) -> Result<OwnerWord, WordError> {
        let change = (kind == WordKind::PlanItem).then_some(PlanChange::Defer);
        OwnerWord::new(kind, text.into(), subj(), 7, v, r.map(String::from), change)
    }

    #[test]
    fn each_kind_builds_and_round_trips() {
        assert_eq!(WordKind::all().len(), 10);
        for k in WordKind::all() {
            let w = word(k, "ok", None, None).unwrap();
            let json = serde_json::to_value(&w).unwrap();
            for f in ["text", "subject", "at_ms"] {
                assert!(json.get(f).is_some(), "{f}");
            }
            assert_eq!(json["kind"], k.machine_name());
            assert_eq!(serde_json::from_value::<OwnerWord>(json).unwrap(), w);
        }
    }

    #[test]
    fn refused_words_are_told_in_plain_words() {
        let told = |e: WordError| RecordError::Word(e).to_string();
        assert_eq!(told(WordError::EmptyText), "the word has no text");
        assert_eq!(told(WordError::EmptySubject), "the word names no project or no target");
        assert_eq!(
            told(WordError::VersionNoWithoutReason),
            "a no to a version needs a reason"
        );
        assert_eq!(
            told(WordError::PlanChangeMissing),
            "a word on a plan item must say what changes"
        );
        assert_eq!(
            told(WordError::PlanChangeNotAllowed),
            "only a word on a plan item may change the plan"
        );
        assert_eq!(
            RecordError::NotOwnerAction.to_string(),
            "only the owner may give this word"
        );
    }

    #[test]
    fn kinds_are_distinct() {
        let set: std::collections::HashSet<_> = WordKind::all().into_iter().collect();
        assert_eq!(set.len(), 10);
    }

    #[test]
    fn labels_are_distinct_and_non_empty() {
        let labels: std::collections::HashSet<_> = WordKind::all().into_iter().map(WordKind::label).collect();
        assert_eq!(labels.len(), 10);
        assert!(labels.iter().all(|l| !l.is_empty()));
    }

    #[test]
    fn no_without_reason_ok_outside_version() {
        assert!(word(WordKind::Stack, "no", Some(Verdict::No), None).is_ok());
    }

    #[test]
    fn text_is_verbatim() {
        let t = "  yes\n ";
        assert_eq!(word(WordKind::View, t, None, None).unwrap().text, t);
    }

    #[test]
    fn empty_inputs_rejected() {
        assert_eq!(word(WordKind::View, "", None, None), Err(WordError::EmptyText));
        assert_eq!(word(WordKind::View, " \n\t", None, None), Err(WordError::EmptyText));
        for (project, target) in [("", "t"), ("p", "")] {
            let s = Subject {
                project: project.into(),
                target: target.into(),
            };
            let r = OwnerWord::new(WordKind::View, "x".into(), s, 1, None, None, None);
            assert_eq!(r, Err(WordError::EmptySubject));
        }
    }

    #[test]
    fn version_no_needs_reason() {
        let no = Some(Verdict::No);
        assert!(word(WordKind::Version, "no", no, None).is_err());
        assert!(word(WordKind::Version, "no", no, Some("  ")).is_err());
        assert!(word(WordKind::Version, "no", no, Some("broken")).is_ok());
        assert!(word(WordKind::Version, "yes", Some(Verdict::Yes), None).is_ok());
    }

    #[test]
    fn unknown_kind_is_error() {
        assert!(serde_json::from_str::<WordKind>("\"bogus\"").is_err());
    }

    #[test]
    fn plan_change_is_required_for_plan_item_only() {
        let s = subj;
        let item = |c| OwnerWord::new(WordKind::PlanItem, "x".into(), s(), 1, None, None, c);
        assert_eq!(item(None), Err(WordError::PlanChangeMissing));
        assert!(item(Some(PlanChange::Override)).is_ok());
        let other = OwnerWord::new(WordKind::View, "x".into(), s(), 1, None, None, Some(PlanChange::Defer));
        assert_eq!(other, Err(WordError::PlanChangeNotAllowed));
    }
}
