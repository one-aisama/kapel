//! The mapping of the Run page of the link to the details of a run (R-104, R-125).

use kapel_link::{RunPage, TestRow};

use crate::data::processes::run::{RunDetails, RunTest, TestState};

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

/// The details of the page; its state and outcome stay as the core words them.
pub(super) fn details(page: RunPage) -> RunDetails {
    RunDetails {
        unit: page.unit,
        attempt: page.attempt,
        device: page.device,
        state: page.state,
        outcome: page.outcome,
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

    /// A stand-in link that has the page of run `7` of project `p` only.
    struct OneRun(RunPage);

    impl Link for OneRun {
        fn page(&mut self, query: &Query) -> Result<Page, LinkError> {
            match query {
                Query::ProjectRun { project, run } if project == "p" && run == "7" => {
                    Ok(Page::ProjectRun(self.0.clone()))
                }
                _ => Err(LinkError::Refused {
                    reason: "no run".to_owned(),
                }),
            }
        }

        fn act(&mut self, _: &Action) -> Result<Done, LinkError> {
            Ok(Done { seq: None })
        }
    }

    #[test]
    fn the_run_page_is_mapped_and_a_refused_query_gives_none() {
        use kapel_link::TestState as Linked;
        let linked = [
            Linked::Pending,
            Linked::Running,
            Linked::Passed,
            Linked::Failed,
            Linked::NotRun,
        ];
        let row = |(n, state): (usize, Linked)| TestRow {
            name: n.to_string(),
            state,
        };
        let page = RunPage {
            id: "7".to_owned(),
            unit: Some("u".to_owned()),
            attempt: Some(2),
            device: Some("d".to_owned()),
            state: "finished".to_owned(),
            outcome: Some("red".to_owned()),
            tests: linked.into_iter().enumerate().map(row).collect(),
        };
        let source = Live::new(Box::new(OneRun(page)));
        use TestState::{Failed, NotRun, Passed, Pending, Running};
        let states = [Pending, Running, Passed, Failed, NotRun];
        let mapped = |(n, state): (usize, TestState)| RunTest {
            name: n.to_string(),
            state,
        };
        let expected = RunDetails {
            unit: Some("u".to_owned()),
            attempt: Some(2),
            device: Some("d".to_owned()),
            state: "finished".to_owned(),
            outcome: Some("red".to_owned()),
            tests: states.into_iter().enumerate().map(mapped).collect(),
        };
        assert_eq!(source.run_details("p", "7"), Some(expected));
        assert_eq!(source.run_details("p", "8"), None);
    }

    #[test]
    fn a_failed_query_gives_no_details() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error.clone()), Err(error));
        assert_eq!(source.run_details("p", "7"), None);
    }
}
