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

/// A trigger that does not fit the state it arrived in; `state` is `None`
/// when the session has not started yet.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("trigger {trigger:?} is not allowed in {}", .state.map_or("a session that has not started".to_string(), |s| format!("state {s:?}")))]
pub struct TransitionError {
    pub state: Option<SessionState>,
    pub trigger: Trigger,
}

/// Next state for a trigger, or an error naming both.
pub fn next(state: Option<SessionState>, trigger: Trigger) -> Result<SessionState, TransitionError> {
    use SessionState as S;
    use Trigger as T;
    let Some(state) = state else {
        return match trigger {
            T::Started => Ok(S::Working),
            _ => Err(TransitionError { state: None, trigger }),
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
        _ => {
            return Err(TransitionError {
                state: Some(state),
                trigger,
            });
        }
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
        for t in TRIGGERS.into_iter().filter(|t| *t != T::Started) {
            let e = next(None, t).unwrap_err();
            assert_eq!((e.state, e.trigger), (None, t));
            assert!(e.to_string().contains("has not started"));
        }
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
                assert_eq!(
                    next(Some(s), t),
                    Err(TransitionError {
                        state: Some(s),
                        trigger: t
                    })
                );
            }
        }
    }

    #[test]
    fn full_table_valid_and_invalid_pairs() {
        let fin = T::TurnResult { is_error: false };
        let err = T::TurnResult { is_error: true };
        let valid = [
            (S::Working, fin, S::Finished),
            (S::Working, err, S::Error),
            (S::Working, T::PermissionRequested, S::WaitingPermission),
            (S::Working, T::QuestionAsked, S::WaitingAnswer),
            (S::WaitingPermission, T::PermissionAnswered, S::Working),
            (S::WaitingAnswer, T::QuestionAnswered, S::Working),
            (S::Working, T::Failed, S::Error),
            (S::WaitingPermission, T::Failed, S::Error),
            (S::WaitingAnswer, T::Failed, S::Error),
            (S::Working, T::Dropped, S::Dropped),
            (S::WaitingPermission, T::Dropped, S::Dropped),
            (S::WaitingAnswer, T::Dropped, S::Dropped),
        ];
        for s in ALL {
            for t in TRIGGERS {
                let got = next(Some(s), t);
                match valid.iter().find(|(vs, vt, _)| *vs == s && *vt == t) {
                    Some((_, _, to)) => assert_eq!(got, Ok(*to), "{s:?} {t:?}"),
                    None => {
                        let e = got.unwrap_err();
                        assert_eq!((e.state, e.trigger), (Some(s), t));
                        assert!(e.to_string().contains(&format!("{s:?}")));
                    }
                }
            }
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
