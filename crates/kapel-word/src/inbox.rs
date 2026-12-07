//! The inbox list: items waiting for the owner across projects and option questions (R-017, R-019).

use crate::authority::{Origin, RecordError, WordRecorder};
use crate::inbox_kind::InboxKind;
use crate::word::{OwnerWord, PlanChange, Subject, Verdict, WordKind};
use std::fmt;

/// Whether an item still waits for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemState {
    Open,
    Answered { word_target: String },
}

/// One thing waiting for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxItem {
    pub id: String,
    pub project: String,
    pub kind: InboxKind,
    pub title: String,
    /// What the decision is about: version number, plan item id or unit; the answer is recorded on it.
    pub subject: String,
    pub options: Vec<String>,
    pub recommended: Option<usize>,
    /// Unit that waits for the answer.
    pub waits_unit: Option<String>,
    /// For a `PlanItemChange` item: the proposed change, so the answer can record a plan item word.
    pub plan_change: Option<PlanChange>,
    pub state: ItemState,
}

/// Why an item could not be made or added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxError {
    OptionCount,
    RecommendationOutside,
    DuplicateId,
    /// The kind needs data that only its own constructor sets.
    KindNeedsData,
    /// The subject is empty, so the answer could never be recorded on anything.
    EmptySubject,
}

/// Why an answer was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerError {
    UnknownItem,
    AlreadyAnswered,
    BadChoice,
    /// A question with options needs a choice; free text is for items without options.
    ChoiceNeeded,
    Record(RecordError),
}

impl fmt::Display for InboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OptionCount => "a question needs two or three options",
            Self::RecommendationOutside => "the recommendation is not one of the options",
            Self::DuplicateId => "an inbox item with this id already exists",
            Self::KindNeedsData => "this kind of inbox item lacks its data",
            Self::EmptySubject => "the inbox item names nothing to decide on",
        })
    }
}

impl fmt::Display for AnswerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownItem => f.write_str("there is no such inbox item"),
            Self::AlreadyAnswered => f.write_str("the inbox item is already answered"),
            Self::BadChoice => f.write_str("the choice is not one of the options"),
            Self::ChoiceNeeded => f.write_str("the question needs a choice among its options"),
            Self::Record(e) => e.fmt(f),
        }
    }
}

/// The recorded word and the unit that may leave "waits for answer" (R-019).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub word: OwnerWord,
    pub item_id: String,
    pub choice: Option<usize>,
    pub unit_to_release: Option<String>,
}

impl InboxItem {
    /// An item without options; a kind that needs data has its own constructor and is refused here.
    pub fn new(id: &str, project: &str, kind: InboxKind, title: &str, subject: &str) -> Result<Self, InboxError> {
        match kind {
            InboxKind::ViewQuestion | InboxKind::PlanItemChange => Err(InboxError::KindNeedsData),
            _ => Self::base(id, project, kind, title, subject),
        }
    }

    fn base(id: &str, project: &str, kind: InboxKind, title: &str, subject: &str) -> Result<Self, InboxError> {
        if subject.trim().is_empty() {
            return Err(InboxError::EmptySubject);
        }
        Ok(Self {
            id: id.into(),
            project: project.into(),
            kind,
            title: title.into(),
            subject: subject.into(),
            options: Vec::new(),
            recommended: None,
            waits_unit: None,
            plan_change: None,
            state: ItemState::Open,
        })
    }

    /// A question on a view of `unit`: 2 or 3 options and a recommendation inside them (R-019).
    pub fn question(
        id: &str,
        project: &str,
        title: &str,
        unit: &str,
        options: Vec<String>,
        recommended: usize,
        waits_unit: Option<String>,
    ) -> Result<Self, InboxError> {
        if !(2..=3).contains(&options.len()) {
            return Err(InboxError::OptionCount);
        }
        if recommended >= options.len() {
            return Err(InboxError::RecommendationOutside);
        }
        Ok(Self {
            options,
            recommended: Some(recommended),
            waits_unit,
            ..Self::base(id, project, InboxKind::ViewQuestion, title, unit)?
        })
    }

    /// A plan item change carrying the proposed change, so the answer can record a plan item word.
    /// Refuses an empty plan item id.
    pub fn plan_item(
        id: &str,
        project: &str,
        title: &str,
        plan_item: &str,
        change: PlanChange,
    ) -> Result<Self, InboxError> {
        Ok(Self {
            plan_change: Some(change),
            ..Self::base(id, project, InboxKind::PlanItemChange, title, plan_item)?
        })
    }
}

/// The kind of word that answers an item of this kind.
///
/// Assumption of the planner: the owner's acknowledgement of a rollback message is recorded
/// as a version word.
pub fn word_kind_for(kind: InboxKind) -> WordKind {
    match kind {
        InboxKind::ViewQuestion => WordKind::View,
        InboxKind::VersionRelease | InboxKind::RollbackMessage => WordKind::Version,
        InboxKind::SecurityLoosening => WordKind::SecurityBan,
        InboxKind::SecurityPermission => WordKind::PermissionAnswer,
        InboxKind::PlanItemChange => WordKind::PlanItem,
        InboxKind::StackChoice => WordKind::Stack,
        InboxKind::CenterQuestion | InboxKind::UsageThreshold => WordKind::CenterAnswer,
        InboxKind::DeviceNeeded => WordKind::DeviceAdmission,
    }
}

/// Items of all projects, in insertion order.
#[derive(Debug, Default)]
pub struct Inbox {
    items: Vec<InboxItem>,
}

impl Inbox {
    pub fn add(&mut self, item: InboxItem) -> Result<(), InboxError> {
        if self.items.iter().any(|i| i.id == item.id) {
            return Err(InboxError::DuplicateId);
        }
        self.items.push(item);
        Ok(())
    }

    /// Open items of all projects; each item carries its project name.
    pub fn open_items(&self) -> Vec<&InboxItem> {
        self.items.iter().filter(|i| i.state == ItemState::Open).collect()
    }

    pub fn open_count(&self) -> usize {
        self.open_items().len()
    }

    /// The header line of the inbox (R-017).
    pub fn header(&self) -> String {
        format!("Waiting for you: {}", self.open_count())
    }

    pub fn by_project(&self, name: &str) -> Vec<&InboxItem> {
        self.open_items().into_iter().filter(|i| i.project == name).collect()
    }

    /// Records the owner's answer through the recorder and closes the item; the text is kept verbatim.
    #[allow(clippy::too_many_arguments, reason = "mirrors the fields of the recorded word")]
    pub fn answer(
        &mut self,
        item_id: &str,
        origin: Origin,
        choice: Option<usize>,
        text: String,
        at_ms: u64,
        verdict: Option<Verdict>,
        reason: Option<String>,
        recorder: &mut WordRecorder,
    ) -> Result<Answer, AnswerError> {
        let item = self
            .items
            .iter_mut()
            .find(|i| i.id == item_id)
            .ok_or(AnswerError::UnknownItem)?;
        let subject = Subject {
            project: item.project.clone(),
            target: item.subject.clone(),
        };
        let kind = word_kind_for(item.kind);
        let refusal = if item.state != ItemState::Open {
            Some(AnswerError::AlreadyAnswered)
        } else if choice.is_some_and(|c| c >= item.options.len()) {
            Some(AnswerError::BadChoice)
        } else if choice.is_none() && !item.options.is_empty() {
            Some(AnswerError::ChoiceNeeded)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            if matches!(origin, Origin::Session { .. }) {
                // The recorder refuses a session and keeps the attempt among its rejections.
                let _ = recorder.record(origin, kind, text, subject, at_ms, verdict, reason, item.plan_change);
            }
            return Err(refusal);
        }
        let word = recorder
            .record(origin, kind, text, subject, at_ms, verdict, reason, item.plan_change)
            .map_err(AnswerError::Record)?;
        item.state = ItemState::Answered {
            word_target: item.subject.clone(),
        };
        Ok(Answer {
            word,
            item_id: item.id.clone(),
            choice,
            unit_to_release: item.waits_unit.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::authority::{AuthError, ProtectedAction, authorize};
    use kapel_model::Role;

    fn panel() -> Origin {
        Origin::OwnerPanel { panel: "main".into() }
    }

    fn view_inbox() -> Result<Inbox, InboxError> {
        let mut inbox = Inbox::default();
        let q = InboxItem::question("q", "p1", "Which view?", "U-9", opts(3), 1, Some("U-9".into()))?;
        inbox.add(q)?;
        inbox.add(InboxItem::new("other", "p2", InboxKind::StackChoice, "t", "stack-1")?)?;
        Ok(inbox)
    }

    fn ask(
        inbox: &mut Inbox,
        rec: &mut WordRecorder,
        choice: Option<usize>,
        origin: Origin,
    ) -> Result<Answer, AnswerError> {
        inbox.answer("q", origin, choice, "the second".into(), 5, None, None, rec)
    }

    fn opts(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("option {i}")).collect()
    }

    #[test]
    fn refused_items_and_answers_are_told_in_plain_words() {
        let items = [
            (InboxError::OptionCount, "a question needs two or three options"),
            (
                InboxError::RecommendationOutside,
                "the recommendation is not one of the options",
            ),
            (InboxError::DuplicateId, "an inbox item with this id already exists"),
            (InboxError::KindNeedsData, "this kind of inbox item lacks its data"),
            (InboxError::EmptySubject, "the inbox item names nothing to decide on"),
        ];
        for (error, words) in items {
            assert_eq!(error.to_string(), words);
        }
        let answers = [
            (AnswerError::UnknownItem, "there is no such inbox item"),
            (AnswerError::AlreadyAnswered, "the inbox item is already answered"),
            (AnswerError::BadChoice, "the choice is not one of the options"),
            (
                AnswerError::ChoiceNeeded,
                "the question needs a choice among its options",
            ),
            (
                AnswerError::Record(RecordError::NotOwnerAction),
                "only the owner may give this word",
            ),
        ];
        for (error, words) in answers {
            assert_eq!(error.to_string(), words);
        }
    }

    #[test]
    fn ten_kinds_in_two_projects() -> Result<(), InboxError> {
        let mut inbox = Inbox::default();
        for project in ["p1", "p2"] {
            for kind in InboxKind::all() {
                let id = format!("{project}-{}", kind.machine_name());
                let item = match kind {
                    InboxKind::ViewQuestion => InboxItem::question(&id, project, "t", "U-1", opts(2), 0, None)?,
                    InboxKind::PlanItemChange => InboxItem::plan_item(&id, project, "t", "PI-1", PlanChange::Defer)?,
                    _ => InboxItem::new(&id, project, kind, "t", "s")?,
                };
                inbox.add(item)?;
            }
        }
        let open = inbox.open_items();
        assert_eq!((inbox.open_count(), open.len()), (20, 20));
        assert_eq!(open.iter().filter(|i| i.project == "p1").count(), 10);
        assert_eq!(inbox.header(), "Waiting for you: 20");
        let second = inbox.by_project("p2");
        assert_eq!(second.len(), 10);
        assert!(second.iter().all(|i| i.project == "p2"));
        assert!(inbox.by_project("none").is_empty());
        Ok(())
    }

    #[test]
    fn duplicate_id_is_rejected() -> Result<(), InboxError> {
        let mut inbox = Inbox::default();
        inbox.add(InboxItem::new("a", "p1", InboxKind::DeviceNeeded, "t", "s")?)?;
        let again = InboxItem::new("a", "p2", InboxKind::StackChoice, "t", "s")?;
        assert_eq!(inbox.add(again), Err(InboxError::DuplicateId));
        assert_eq!(inbox.open_count(), 1);
        Ok(())
    }

    #[test]
    fn question_needs_two_or_three_options() -> Result<(), InboxError> {
        for n in [1, 4] {
            let made = InboxItem::question("a", "p", "t", "U-1", opts(n), 0, None);
            assert_eq!(made.err(), Some(InboxError::OptionCount));
        }
        let made = InboxItem::question("a", "p", "t", "U-1", opts(2), 2, None);
        assert_eq!(made.err(), Some(InboxError::RecommendationOutside));
        let ok = InboxItem::question("a", "p", "t", "U-9", opts(3), 1, Some("U-9".into()))?;
        assert_eq!((ok.recommended, ok.waits_unit.as_deref()), (Some(1), Some("U-9")));
        Ok(())
    }

    #[test]
    fn kinds_with_data_refuse_plain_new() {
        for kind in [InboxKind::ViewQuestion, InboxKind::PlanItemChange] {
            assert_eq!(
                InboxItem::new("a", "p", kind, "t", "s").err(),
                Some(InboxError::KindNeedsData)
            );
        }
    }

    #[test]
    fn plan_item_carries_its_change() -> Result<(), InboxError> {
        let item = InboxItem::plan_item("a", "p", "t", "PI-1", PlanChange::Withdraw)?;
        assert_eq!(item.kind, InboxKind::PlanItemChange);
        assert_eq!(item.plan_change, Some(PlanChange::Withdraw));
        Ok(())
    }

    #[test]
    fn open_items_keep_insertion_order() -> Result<(), InboxError> {
        let mut inbox = Inbox::default();
        for id in ["c", "a", "b"] {
            inbox.add(InboxItem::new(id, "p", InboxKind::StackChoice, "t", "s")?)?;
        }
        let ids: Vec<&str> = inbox.open_items().iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["c", "a", "b"]);
        Ok(())
    }

    #[test]
    fn word_kind_for_all_ten() {
        use WordKind::*;
        let expected = [
            View,
            Version,
            SecurityBan,
            PermissionAnswer,
            PlanItem,
            Stack,
            CenterAnswer,
            DeviceAdmission,
            Version,
            CenterAnswer,
        ];
        assert_eq!(InboxKind::all().map(word_kind_for), expected);
    }

    #[test]
    fn answer_records_view_word_and_releases_unit() -> Result<(), String> {
        let mut inbox = view_inbox().map_err(|e| format!("{e:?}"))?;
        let mut rec = WordRecorder::new();
        let a = ask(&mut inbox, &mut rec, Some(1), panel()).map_err(|e| format!("{e:?}"))?;
        assert_eq!((a.word.kind, a.word.text.as_str()), (WordKind::View, "the second"));
        assert_eq!((a.choice, a.item_id.as_str()), (Some(1), "q"));
        assert_eq!(a.unit_to_release.as_deref(), Some("U-9"));
        Ok(())
    }

    #[test]
    fn answered_item_leaves_every_list() -> Result<(), String> {
        let mut inbox = view_inbox().map_err(|e| format!("{e:?}"))?;
        let mut rec = WordRecorder::new();
        assert_eq!(inbox.header(), "Waiting for you: 2");
        ask(&mut inbox, &mut rec, Some(0), panel()).map_err(|e| format!("{e:?}"))?;
        assert_eq!(
            (inbox.open_count(), inbox.header()),
            (1, "Waiting for you: 1".to_string())
        );
        assert!(inbox.open_items().iter().all(|i| i.id != "q"));
        assert!(inbox.by_project("p1").is_empty());
        assert_eq!(
            ask(&mut inbox, &mut rec, Some(0), panel()),
            Err(AnswerError::AlreadyAnswered)
        );
        Ok(())
    }

    #[test]
    fn refused_answers_leave_item_open() -> Result<(), InboxError> {
        let mut inbox = view_inbox()?;
        let mut rec = WordRecorder::new();
        let session = Origin::Session {
            role: Role::Executor,
            session: "s".into(),
        };
        let refused = ask(&mut inbox, &mut rec, Some(0), session);
        assert_eq!(refused, Err(AnswerError::Record(RecordError::NotOwnerAction)));
        assert_eq!(ask(&mut inbox, &mut rec, Some(3), panel()), Err(AnswerError::BadChoice));
        let unknown = inbox.answer("nope", panel(), None, "x".into(), 1, None, None, &mut rec);
        assert_eq!(unknown, Err(AnswerError::UnknownItem));
        assert_eq!((inbox.open_count(), inbox.by_project("p1").len()), (2, 1));
        Ok(())
    }

    #[test]
    fn plan_item_answer_records_its_change() -> Result<(), String> {
        let mut inbox = Inbox::default();
        let item = InboxItem::plan_item("pi", "p", "t", "PI-7", PlanChange::Defer).map_err(|e| format!("{e:?}"))?;
        inbox.add(item).map_err(|e| format!("{e:?}"))?;
        let mut rec = WordRecorder::new();
        let a = inbox.answer("pi", panel(), None, "later".into(), 7, None, None, &mut rec);
        let a = a.map_err(|e| format!("{e:?}"))?;
        assert_eq!(
            (a.word.kind, a.word.plan_change),
            (WordKind::PlanItem, Some(PlanChange::Defer))
        );
        assert_eq!(a.unit_to_release, None);
        assert_eq!(a.word.subject.target, "PI-7");
        Ok(())
    }

    #[test]
    fn answer_is_recorded_on_the_subject() -> Result<(), String> {
        let mut inbox = Inbox::default();
        let release = InboxItem::new("rel-item", "p", InboxKind::VersionRelease, "t", "v1.2.0");
        inbox
            .add(release.map_err(|e| format!("{e:?}"))?)
            .map_err(|e| format!("{e:?}"))?;
        let mut rec = WordRecorder::new();
        let a = inbox.answer(
            "rel-item",
            panel(),
            None,
            "go".into(),
            3,
            Some(Verdict::Yes),
            None,
            &mut rec,
        );
        let a = a.map_err(|e| format!("{e:?}"))?;
        assert_eq!(a.word.subject.target, "v1.2.0");
        let mut view = view_inbox().map_err(|e| format!("{e:?}"))?;
        let a = ask(&mut view, &mut rec, Some(1), panel()).map_err(|e| format!("{e:?}"))?;
        assert_eq!(a.word.subject.target, "U-9");
        Ok(())
    }

    #[test]
    fn question_with_options_needs_a_choice() -> Result<(), InboxError> {
        let mut inbox = view_inbox()?;
        let mut rec = WordRecorder::new();
        assert_eq!(ask(&mut inbox, &mut rec, None, panel()), Err(AnswerError::ChoiceNeeded));
        assert_eq!(inbox.open_count(), 2);
        Ok(())
    }

    #[test]
    fn session_failing_an_earlier_check_is_still_counted() -> Result<(), InboxError> {
        let mut inbox = view_inbox()?;
        let mut rec = WordRecorder::new();
        let session = || Origin::Session {
            role: Role::Executor,
            session: "s".into(),
        };
        assert_eq!(
            ask(&mut inbox, &mut rec, Some(9), session()),
            Err(AnswerError::BadChoice)
        );
        assert_eq!(
            ask(&mut inbox, &mut rec, None, session()),
            Err(AnswerError::ChoiceNeeded)
        );
        assert_eq!(rec.rejections().len(), 2);
        assert_eq!(rec.rejections()[0].subject.target, "U-9");
        assert_eq!(inbox.open_count(), 2);
        Ok(())
    }

    #[test]
    fn every_constructor_refuses_an_empty_subject() {
        for subject in ["", " ", "\t\n"] {
            for kind in InboxKind::all() {
                if matches!(kind, InboxKind::ViewQuestion | InboxKind::PlanItemChange) {
                    continue;
                }
                assert_eq!(
                    InboxItem::new("a", "p", kind, "t", subject).err(),
                    Some(InboxError::EmptySubject)
                );
            }
            let question = InboxItem::question("a", "p", "t", subject, opts(2), 0, None);
            assert_eq!(question.err(), Some(InboxError::EmptySubject));
            let plan = InboxItem::plan_item("a", "p", "t", subject, PlanChange::Defer);
            assert_eq!(plan.err(), Some(InboxError::EmptySubject));
        }
    }

    #[test]
    fn empty_subject_is_checked_after_the_kind_and_option_rules() {
        assert_eq!(
            InboxItem::new("a", "p", InboxKind::ViewQuestion, "t", "").err(),
            Some(InboxError::KindNeedsData)
        );
        assert_eq!(
            InboxItem::question("a", "p", "t", "", opts(1), 0, None).err(),
            Some(InboxError::OptionCount)
        );
        assert_eq!(
            InboxItem::question("a", "p", "t", "", opts(2), 5, None).err(),
            Some(InboxError::RecommendationOutside)
        );
    }

    #[test]
    fn version_word_authorizes_its_release() -> Result<(), String> {
        let mut inbox = Inbox::default();
        let item = InboxItem::new("rel", "p", InboxKind::VersionRelease, "Release 1.2.0", "v1.2.0");
        inbox
            .add(item.map_err(|e| format!("{e:?}"))?)
            .map_err(|e| format!("{e:?}"))?;
        let mut rec = WordRecorder::new();
        let a = inbox.answer("rel", panel(), None, "go".into(), 3, Some(Verdict::Yes), None, &mut rec);
        let a = a.map_err(|e| format!("{e:?}"))?;
        let subject = Subject {
            project: "p".into(),
            target: "v1.2.0".into(),
        };
        assert_eq!(
            authorize(ProtectedAction::ReleaseVersion, &subject, Some(&a.word)),
            Ok(())
        );
        let other = Subject {
            project: "p".into(),
            target: "v1.3.0".into(),
        };
        let wrong = authorize(ProtectedAction::ReleaseVersion, &other, Some(&a.word));
        assert_eq!(wrong, Err(AuthError::WrongSubject));
        assert_eq!(
            authorize(ProtectedAction::ReleaseVersion, &subject, None),
            Err(AuthError::NoWord)
        );
        Ok(())
    }

    #[test]
    fn refusing_version_word_does_not_authorize() -> Result<(), String> {
        let mut inbox = Inbox::default();
        let item = InboxItem::new("rel", "p", InboxKind::VersionRelease, "Release 1.2.0", "v1.2.0");
        inbox
            .add(item.map_err(|e| format!("{e:?}"))?)
            .map_err(|e| format!("{e:?}"))?;
        let mut rec = WordRecorder::new();
        let reason = Some("not ready".to_string());
        let a = inbox.answer(
            "rel",
            panel(),
            None,
            "no".into(),
            3,
            Some(Verdict::No),
            reason,
            &mut rec,
        );
        let a = a.map_err(|e| format!("{e:?}"))?;
        let subject = Subject {
            project: "p".into(),
            target: "v1.2.0".into(),
        };
        assert_eq!(
            authorize(ProtectedAction::ReleaseVersion, &subject, Some(&a.word)),
            Err(AuthError::Refused)
        );
        Ok(())
    }
}
