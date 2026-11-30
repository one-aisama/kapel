//! Session states, triggers and the pure transition function (R-004, R-006).

use serde::{Deserialize, Serialize};

/// Where a session is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Working,
    WaitingAnswer,
    WaitingPermission,
    Finished,
    Error,
    Dropped,
}

impl SessionState {
    /// English label shown on the Session page.
    pub fn label(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::WaitingAnswer => "waiting_answer",
            Self::WaitingPermission => "waiting_permission",
            Self::Finished => "finished",
            Self::Error => "error",
            Self::Dropped => "dropped",
        }
    }

    /// Terminal states accept no trigger.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Finished | Self::Error | Self::Dropped)
    }
}

/// An event that may move a session to another state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Started,
    TurnResult { is_error: bool },
    PermissionRequested,
    PermissionAnswered,
    QuestionAsked,
    QuestionAnswered,
    Failed,
    Dropped,
}

/// A trigger that does not fit the state it arrived in.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("trigger {trigger:?} is not allowed in state {state:?}")]
pub struct TransitionError {
    pub state: SessionState,
    pub trigger: Trigger,
}

/// Next state for a trigger, or an error naming both.
pub fn next(state: Option<SessionState>, trigger: Trigger) -> Result<SessionState, TransitionError> {
    use SessionState as S;
    use Trigger as T;
    let Some(state) = state else {
        return match trigger {
            T::Started => Ok(S::Working),
            _ => Err(TransitionError {
                state: S::Dropped,
                trigger,
            }),
        };
    };
    let to = match (state, trigger) {
        (S::Working, T::TurnResult { is_error: false }) => S::Finished,
        (S::Working, T::TurnResult { is_error: true }) => S::Error,
        (S::Working, T::PermissionRequested) => S::WaitingPermission,
        (S::WaitingPermission, T::PermissionAnswered) => S::Working,
        (S::Working, T::QuestionAsked) => S::WaitingAnswer,
        (S::WaitingAnswer, T::QuestionAnswered) => S::Working,
        (s, T::Failed) if !s.is_terminal() => S::Error,
        (s, T::Dropped) if !s.is_terminal() => S::Dropped,
        _ => return Err(TransitionError { state, trigger }),
    };
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::SessionState as S;
    use super::Trigger as T;
    use super::*;

    const ALL: [S; 6] = [
        S::Working,
        S::WaitingAnswer,
        S::WaitingPermission,
        S::Finished,
        S::Error,
        S::Dropped,
    ];
    const TRIGGERS: [T; 9] = [
        T::Started,
        T::TurnResult { is_error: false },
        T::TurnResult { is_error: true },
        T::PermissionRequested,
        T::PermissionAnswered,
        T::QuestionAsked,
        T::QuestionAnswered,
        T::Failed,
        T::Dropped,
    ];

    #[test]
    fn started_creates_working() {
        assert_eq!(next(None, T::Started), Ok(S::Working));
        assert!(next(None, T::Failed).is_err());
    }

    #[test]
    fn valid_transitions() {
        let ok = |s, t, to| assert_eq!(next(Some(s), t), Ok(to), "{s:?} {t:?}");
        ok(S::Working, T::TurnResult { is_error: false }, S::Finished);
        ok(S::Working, T::TurnResult { is_error: true }, S::Error);
        ok(S::Working, T::PermissionRequested, S::WaitingPermission);
        ok(S::WaitingPermission, T::PermissionAnswered, S::Working);
        ok(S::Working, T::QuestionAsked, S::WaitingAnswer);
        ok(S::WaitingAnswer, T::QuestionAnswered, S::Working);
        for s in ALL.into_iter().filter(|s| !s.is_terminal()) {
            ok(s, T::Failed, S::Error);
            ok(s, T::Dropped, S::Dropped);
        }
    }

    #[test]
    fn terminal_states_reject_everything() {
        for s in ALL.into_iter().filter(|s| s.is_terminal()) {
            for t in TRIGGERS {
                assert_eq!(next(Some(s), t), Err(TransitionError { state: s, trigger: t }));
            }
        }
    }

    #[test]
    fn invalid_pairs_name_state_and_trigger() {
        let bad = [
            (S::Working, T::PermissionAnswered),
            (S::Working, T::QuestionAnswered),
            (S::Working, T::Started),
            (S::WaitingPermission, T::QuestionAnswered),
            (S::WaitingPermission, T::TurnResult { is_error: false }),
            (S::WaitingAnswer, T::PermissionAnswered),
            (S::WaitingAnswer, T::QuestionAsked),
        ];
        for (s, t) in bad {
            let e = next(Some(s), t).unwrap_err();
            assert_eq!((e.state, e.trigger), (s, t));
            assert!(e.to_string().contains(&format!("{s:?}")));
        }
    }

    #[test]
    fn labels_match_serde_names() {
        for s in ALL {
            let json = serde_json::to_string(&s).unwrap();
            assert_eq!(json, format!("\"{}\"", s.label()));
        }
    }
}
