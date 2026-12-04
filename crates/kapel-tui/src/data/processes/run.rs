//! The details of one run: where it stands and its tests (R-104, R-125).

use crate::text::t;

/// Where one test of a run stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TestState {
    Pending,
    Running,
    Passed,
    Failed,
    NotRun,
}

impl TestState {
    /// The visible name of the state.
    pub fn label(self) -> String {
        t(match self {
            Self::Pending => "processes.test_pending",
            Self::Running => "processes.test_running",
            Self::Passed => "processes.test_passed",
            Self::Failed => "processes.test_failed",
            Self::NotRun => "processes.test_not_run",
        })
    }
}

/// One test of a run.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RunTest {
    pub name: String,
    pub state: TestState,
}

/// One run; a detail its source does not carry is `None`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RunDetails {
    pub unit: Option<String>,
    pub attempt: Option<u32>,
    pub device: Option<String>,
    /// The state as the core words it.
    pub state: String,
    /// The outcome as the core words it.
    pub outcome: Option<String>,
    pub tests: Vec<RunTest>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Lang, set_lang};

    #[test]
    fn every_test_state_has_a_label_in_both_languages() {
        use TestState::{Failed, NotRun, Passed, Pending, Running};
        let keys = ["pending", "running", "passed", "failed", "not_run"];
        for lang in [Lang::Ru, Lang::En] {
            set_lang(lang);
            for (state, key) in [Pending, Running, Passed, Failed, NotRun].into_iter().zip(keys) {
                let key = format!("processes.test_{key}");
                assert_eq!(state.label(), t(&key));
                // `t()` returns the key itself when the locale lacks it.
                assert_ne!(state.label(), key);
            }
        }
    }
}
