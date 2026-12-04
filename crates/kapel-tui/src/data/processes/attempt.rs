//! The attempt of a unit: its steps, runs and tests (R-104, R-125).

use super::run::RunTest;
use crate::text::t;

/// Where one step of an attempt stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StepState {
    Done,
    Current,
    Pending,
}

impl StepState {
    /// The visible name of the state.
    pub fn label(self) -> String {
        t(match self {
            Self::Done => "processes.step_done",
            Self::Current => "processes.step_current",
            Self::Pending => "processes.step_pending",
        })
    }
}

/// One step of an attempt.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Step {
    pub name: String,
    pub state: StepState,
}

/// One run of an attempt.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AttemptRun {
    pub id: String,
    /// The state as the core words it.
    pub state: String,
    /// The outcome as the core words it.
    pub outcome: Option<String>,
}

/// The attempt of a unit; a detail its source does not carry is `None`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AttemptDetails {
    pub attempt: Option<u32>,
    /// The status as the core words it.
    pub status: Option<String>,
    pub steps: Vec<Step>,
    pub runs: Vec<AttemptRun>,
    pub tests: Vec<RunTest>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Lang, set_lang};

    #[test]
    fn every_step_state_has_a_label_in_both_languages() {
        use StepState::{Current, Done, Pending};
        let keys = ["done", "current", "pending"];
        for lang in [Lang::Ru, Lang::En] {
            set_lang(lang);
            for (state, key) in [Done, Current, Pending].into_iter().zip(keys) {
                let key = format!("processes.step_{key}");
                assert_eq!(state.label(), t(&key));
                // `t()` returns the key itself when the locale lacks it.
                assert_ne!(state.label(), key);
            }
        }
    }
}
