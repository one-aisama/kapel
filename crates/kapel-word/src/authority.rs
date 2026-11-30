//! Who may record the owner's word: only an owner panel action (R-021).

use crate::word::{OwnerWord, Subject, Verdict, WordError, WordKind};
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
    ) -> Result<OwnerWord, RecordError> {
        match &origin {
            Origin::OwnerPanel { panel } if !panel.trim().is_empty() => {
                OwnerWord::new(kind, text, subject, at_ms, verdict, reason).map_err(RecordError::Word)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(r: &mut WordRecorder, o: Origin, kind: WordKind) -> Result<OwnerWord, RecordError> {
        let subject = Subject {
            project: "p".into(),
            target: "t".into(),
        };
        r.record(o, kind, "ok".into(), subject, 1, Some(Verdict::Yes), None)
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
}
