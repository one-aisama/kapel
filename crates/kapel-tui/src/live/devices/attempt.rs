//! The mapping of the Attempt page of the link to the attempt of a unit (R-104, R-125).

use kapel_link::{AttemptPage, AttemptStepRow, RunRef, TestRow};

use crate::data::processes::attempt::{AttemptDetails, AttemptRun, Step, StepState};
use crate::data::processes::run::{RunTest, TestState};

fn step(row: AttemptStepRow) -> Step {
    let state = match row.state {
        kapel_link::StepState::Done => StepState::Done,
        kapel_link::StepState::Current => StepState::Current,
        kapel_link::StepState::Pending => StepState::Pending,
    };
    Step { name: row.step, state }
}

fn run(row: RunRef) -> AttemptRun {
    AttemptRun {
        id: row.id,
        state: row.state,
        outcome: row.outcome,
    }
}

fn test(row: TestRow) -> RunTest {
    let state = match row.state {
        kapel_link::TestState::Pending => TestState::Pending,
        kapel_link::TestState::Running => TestState::Running,
        kapel_link::TestState::Passed => TestState::Passed,
        kapel_link::TestState::Failed => TestState::Failed,
        kapel_link::TestState::NotRun => TestState::NotRun,
    };
    RunTest { name: row.name, state }
}

/// The attempt of the page; its names, states and status stay as the core words them.
pub(super) fn details(page: AttemptPage) -> AttemptDetails {
    AttemptDetails {
        attempt: page.attempt,
        status: page.status,
        steps: page.steps.into_iter().map(step).collect(),
        runs: page.runs.into_iter().map(run).collect(),
        tests: page.tests.into_iter().map(test).collect(),
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Action, Done, Link, LinkError, Page, Query};

    use super::*;
    use crate::data::processes::ProcessSource;
    use crate::live::Live;
    use crate::live::tests::live;

    /// A stand-in link that has the attempt of unit `u` of project `p` only.
    struct OneAttempt(AttemptPage);

    impl Link for OneAttempt {
        fn page(&mut self, query: &Query) -> Result<Page, LinkError> {
            match query {
                Query::ProjectAttempt { project, unit } if project == "p" && unit == "u" => {
                    Ok(Page::ProjectAttempt(self.0.clone()))
                }
                _ => Err(LinkError::Refused {
                    reason: "no unit".to_owned(),
                }),
            }
        }

        fn act(&mut self, _: &Action) -> Result<Done, LinkError> {
            Ok(Done { seq: None })
        }
    }

    #[test]
    fn the_attempt_page_is_mapped_and_a_refused_query_gives_none() {
        use kapel_link::StepState as Linked;
        let linked = [Linked::Done, Linked::Current, Linked::Pending];
        let step_row = |(n, state): (usize, Linked)| AttemptStepRow {
            step: n.to_string(),
            state,
            result: None,
        };
        use kapel_link::TestState as LinkedTest;
        let linked_tests = [
            LinkedTest::Pending,
            LinkedTest::Running,
            LinkedTest::Passed,
            LinkedTest::Failed,
            LinkedTest::NotRun,
        ];
        let test_row = |(n, state): (usize, LinkedTest)| TestRow {
            name: n.to_string(),
            state,
        };
        let page = AttemptPage {
            unit: "u".to_owned(),
            attempt: Some(2),
            status: Some("waiting".to_owned()),
            steps: linked.into_iter().enumerate().map(step_row).collect(),
            runs: vec![RunRef {
                id: "7".to_owned(),
                state: "finished".to_owned(),
                outcome: Some("red".to_owned()),
            }],
            tests: linked_tests.into_iter().enumerate().map(test_row).collect(),
        };
        let source = Live::new(Box::new(OneAttempt(page)));
        let states = [StepState::Done, StepState::Current, StepState::Pending];
        let mapped_step = |(n, state): (usize, StepState)| Step {
            name: n.to_string(),
            state,
        };
        use TestState::{Failed, NotRun, Passed, Pending, Running};
        let test_states = [Pending, Running, Passed, Failed, NotRun];
        let mapped_test = |(n, state): (usize, TestState)| RunTest {
            name: n.to_string(),
            state,
        };
        let expected = AttemptDetails {
            attempt: Some(2),
            status: Some("waiting".to_owned()),
            steps: states.into_iter().enumerate().map(mapped_step).collect(),
            runs: vec![AttemptRun {
                id: "7".to_owned(),
                state: "finished".to_owned(),
                outcome: Some("red".to_owned()),
            }],
            tests: test_states.into_iter().enumerate().map(mapped_test).collect(),
        };
        assert_eq!(source.attempt("p", "u"), Some(expected));
        assert_eq!(source.attempt("p", "v"), None);
    }

    #[test]
    fn a_failed_query_gives_no_attempt() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error.clone()), Err(error));
        assert_eq!(source.attempt("p", "u"), None);
    }
}
