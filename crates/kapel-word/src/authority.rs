//! Who may record the owner's word and which protected actions it authorizes (R-021).

use crate::word::{OwnerWord, PlanChange, Subject, Verdict, WordError, WordKind};
use kapel_model::Role;

/// Where a request to record a word comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    OwnerPanel { panel: String },
    Session { role: Role, session: String },
}

/// Why recording was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordError {
    NotOwnerAction,
    Word(WordError),
}

/// A refused attempt, kept as plain data for the journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    pub origin: Origin,
    pub kind: WordKind,
    pub subject: Subject,
}

/// The only path to a word meant for the journal.
#[derive(Debug, Default)]
pub struct WordRecorder {
    rejections: Vec<Rejection>,
}

impl WordRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a word only for an owner panel action; any session is refused and remembered.
    #[allow(
        clippy::too_many_arguments,
        reason = "mirrors the fields of OwnerWord plus the origin"
    )]
    pub fn record(
        &mut self,
        origin: Origin,
        kind: WordKind,
        text: String,
        subject: Subject,
        at_ms: u64,
        verdict: Option<Verdict>,
        reason: Option<String>,
        plan_change: Option<PlanChange>,
    ) -> Result<OwnerWord, RecordError> {
        match &origin {
            Origin::OwnerPanel { panel } if !panel.trim().is_empty() => {
                OwnerWord::new(kind, text, subject, at_ms, verdict, reason, plan_change).map_err(RecordError::Word)
            }
            _ => {
                self.rejections.push(Rejection { origin, kind, subject });
                Err(RecordError::NotOwnerAction)
            }
        }
    }

    /// Refused attempts, in order.
    pub fn rejections(&self) -> &[Rejection] {
        &self.rejections
    }
}

/// Actions that need the owner's word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectedAction {
    ReleaseVersion,
    WithdrawOwnerViewItem,
    OverrideOwnerViewItem,
    DeferOwnerViewItem,
    LoosenSecurityBan,
}

impl ProtectedAction {
    /// The kind of word that covers this action.
    pub fn required_word_kind(self) -> WordKind {
        match self {
            Self::ReleaseVersion => WordKind::Version,
            Self::WithdrawOwnerViewItem | Self::OverrideOwnerViewItem | Self::DeferOwnerViewItem => WordKind::PlanItem,
            Self::LoosenSecurityBan => WordKind::SecurityBan,
        }
    }

    /// The plan change a word must name to cover this action, if it is a plan action.
    pub fn required_plan_change(self) -> Option<PlanChange> {
        match self {
            Self::WithdrawOwnerViewItem => Some(PlanChange::Withdraw),
            Self::OverrideOwnerViewItem => Some(PlanChange::Override),
            Self::DeferOwnerViewItem => Some(PlanChange::Defer),
            Self::ReleaseVersion | Self::LoosenSecurityBan => None,
        }
    }
}

/// Why an action is not authorized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    NoWord,
    WrongKind,
    WrongSubject,
    WrongPlanChange,
    NoVerdict,
    Refused,
}

/// Checks that the owner's word covers the action on this subject.
pub fn authorize(action: ProtectedAction, subject: &Subject, word: Option<&OwnerWord>) -> Result<(), AuthError> {
    let word = word.ok_or(AuthError::NoWord)?;
    if word.kind != action.required_word_kind() {
        return Err(AuthError::WrongKind);
    }
    if &word.subject != subject {
        return Err(AuthError::WrongSubject);
    }
    if word.plan_change != action.required_plan_change() {
        return Err(AuthError::WrongPlanChange);
    }
    match word.verdict {
        Some(Verdict::Yes) => Ok(()),
        Some(Verdict::No) => Err(AuthError::Refused),
        None => Err(AuthError::NoVerdict),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(r: &mut WordRecorder, o: Origin, kind: WordKind) -> Result<OwnerWord, RecordError> {
        let subject = Subject {
            project: "p".into(),
            target: "t".into(),
        };
        r.record(o, kind, "ok".into(), subject, 1, Some(Verdict::Yes), None, None)
    }

    fn panel(name: &str) -> Origin {
        Origin::OwnerPanel { panel: name.into() }
    }

    fn session(role: Role) -> Origin {
        Origin::Session {
            role,
            session: "s1".into(),
        }
    }

    #[test]
    fn center_session_words_are_rejected_and_kept() {
        let mut r = WordRecorder::new();
        for k in [WordKind::Version, WordKind::PlanItem, WordKind::SecurityBan] {
            assert_eq!(rec(&mut r, session(Role::Center), k), Err(RecordError::NotOwnerAction));
        }
        assert_eq!(r.rejections().len(), 3);
        assert_eq!(r.rejections()[0].kind, WordKind::Version);
        assert_eq!(r.rejections()[0].subject.target, "t");
    }

    #[test]
    fn other_roles_are_rejected() {
        let mut r = WordRecorder::new();
        for role in [Role::Executor, Role::Reviewer, Role::Program] {
            assert_eq!(
                rec(&mut r, session(role), WordKind::Stack),
                Err(RecordError::NotOwnerAction)
            );
        }
        assert_eq!(r.rejections().len(), 3);
    }

    #[test]
    fn empty_panel_name_is_rejected() {
        let mut r = WordRecorder::new();
        assert_eq!(
            rec(&mut r, panel(" "), WordKind::View),
            Err(RecordError::NotOwnerAction)
        );
        assert_eq!(r.rejections().len(), 1);
    }

    #[test]
    fn owner_panel_records() {
        let mut r = WordRecorder::new();
        let w = rec(&mut r, panel("main"), WordKind::View);
        assert_eq!(w.map(|w| w.kind), Ok(WordKind::View));
        assert!(r.rejections().is_empty());
    }

    fn subj(t: &str) -> Subject {
        Subject {
            project: "p".into(),
            target: t.into(),
        }
    }

    fn say(r: &mut WordRecorder, kind: WordKind, t: &str, v: Option<Verdict>) -> OwnerWord {
        let c = (kind == WordKind::PlanItem).then_some(PlanChange::Withdraw);
        let w = r.record(panel("main"), kind, "ok".into(), subj(t), 1, v, Some("why".into()), c);
        w.expect("owner panel records")
    }

    const THREE: [ProtectedAction; 3] = [
        ProtectedAction::ReleaseVersion,
        ProtectedAction::WithdrawOwnerViewItem,
        ProtectedAction::LoosenSecurityBan,
    ];

    #[test]
    fn no_word_fails_and_panel_words_pass() {
        let mut r = WordRecorder::new();
        for a in THREE {
            assert_eq!(authorize(a, &subj("t"), None), Err(AuthError::NoWord));
            let w = say(&mut r, a.required_word_kind(), "t", Some(Verdict::Yes));
            assert_eq!(authorize(a, &subj("t"), Some(&w)), Ok(()));
        }
    }

    #[test]
    fn word_is_bound_to_subject_kind_and_verdict() {
        let mut r = WordRecorder::new();
        let a = ProtectedAction::ReleaseVersion;
        let w = say(&mut r, WordKind::Version, "a", Some(Verdict::Yes));
        assert_eq!(authorize(a, &subj("b"), Some(&w)), Err(AuthError::WrongSubject));
        let other = Subject {
            project: "q".into(),
            target: "a".into(),
        };
        assert_eq!(authorize(a, &other, Some(&w)), Err(AuthError::WrongSubject));
        let stack = say(&mut r, WordKind::Stack, "a", Some(Verdict::Yes));
        assert_eq!(authorize(a, &subj("a"), Some(&stack)), Err(AuthError::WrongKind));
        let no = say(&mut r, WordKind::Version, "a", Some(Verdict::No));
        assert_eq!(authorize(a, &subj("a"), Some(&no)), Err(AuthError::Refused));
    }

    #[test]
    fn action_to_kind_mapping_is_pinned() {
        use ProtectedAction::*;
        assert_eq!(ReleaseVersion.required_word_kind(), WordKind::Version);
        for a in [WithdrawOwnerViewItem, OverrideOwnerViewItem, DeferOwnerViewItem] {
            assert_eq!(a.required_word_kind(), WordKind::PlanItem);
        }
        assert_eq!(LoosenSecurityBan.required_word_kind(), WordKind::SecurityBan);
    }

    #[test]
    fn no_verdict_refuses_for_every_kind() {
        let mut r = WordRecorder::new();
        let ban = say(&mut r, WordKind::SecurityBan, "a", Some(Verdict::No));
        let item = say(&mut r, WordKind::PlanItem, "a", Some(Verdict::No));
        let l = ProtectedAction::LoosenSecurityBan;
        let w = ProtectedAction::WithdrawOwnerViewItem;
        assert_eq!(authorize(l, &subj("a"), Some(&ban)), Err(AuthError::Refused));
        assert_eq!(authorize(w, &subj("a"), Some(&item)), Err(AuthError::Refused));
    }

    #[test]
    fn session_with_owner_role_is_rejected_and_keeps_origin() {
        let mut r = WordRecorder::new();
        let o = session(Role::Owner);
        assert_eq!(rec(&mut r, o.clone(), WordKind::View), Err(RecordError::NotOwnerAction));
        assert_eq!(r.rejections()[0].origin, o);
    }

    #[test]
    fn invalid_word_from_panel_is_a_word_error() {
        let mut r = WordRecorder::new();
        let s = subj("t");
        let res = r.record(panel("main"), WordKind::View, " ".into(), s, 1, None, None, None);
        assert_eq!(res, Err(RecordError::Word(WordError::EmptyText)));
        assert!(r.rejections().is_empty());
    }

    #[test]
    fn missing_verdict_is_not_a_yes() {
        let mut r = WordRecorder::new();
        let w = say(&mut r, WordKind::Version, "a", None);
        let a = ProtectedAction::ReleaseVersion;
        assert_eq!(authorize(a, &subj("a"), Some(&w)), Err(AuthError::NoVerdict));
    }

    #[test]
    fn plan_word_must_name_the_same_change() {
        use ProtectedAction::*;
        let mut r = WordRecorder::new();
        let w = say(&mut r, WordKind::PlanItem, "a", Some(Verdict::Yes));
        assert_eq!(authorize(WithdrawOwnerViewItem, &subj("a"), Some(&w)), Ok(()));
        for a in [DeferOwnerViewItem, OverrideOwnerViewItem] {
            assert_eq!(authorize(a, &subj("a"), Some(&w)), Err(AuthError::WrongPlanChange));
        }
        let defer = r.record(
            panel("main"),
            WordKind::PlanItem,
            "ok".into(),
            subj("a"),
            1,
            Some(Verdict::Yes),
            None,
            Some(PlanChange::Defer),
        );
        let defer = defer.expect("owner panel records");
        assert_eq!(authorize(DeferOwnerViewItem, &subj("a"), Some(&defer)), Ok(()));
        assert_eq!(
            authorize(WithdrawOwnerViewItem, &subj("a"), Some(&defer)),
            Err(AuthError::WrongPlanChange)
        );
    }
}
