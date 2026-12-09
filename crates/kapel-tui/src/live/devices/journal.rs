//! The mapping of the journal page of the link to the journal of a unit (R-098, R-125).

use kapel_link::{JournalLine, JournalPage};

use super::clock;
use crate::data::processes::journal::{JournalEntry, UnitJournal};

fn entry(line: JournalLine) -> JournalEntry {
    JournalEntry {
        time: clock(line.at_ms),
        kind: line.kind,
        role: line.role,
        outcome: line.outcome,
        no_result_steps: line.no_result_steps,
    }
}

/// The journal of the page, its lines in the order of the page.
pub(super) fn unit_journal(page: JournalPage) -> UnitJournal {
    UnitJournal {
        lines: page.lines.into_iter().map(entry).collect(),
        older: page.older,
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Action, Done, Link, LinkError, Page, Query};

    use super::*;
    use crate::data::processes::ProcessSource;
    use crate::live::Live;
    use crate::live::tests::live;

    /// A stand-in link that has the newest journal of unit `u` of project `p` only.
    struct OneJournal(JournalPage);

    impl Link for OneJournal {
        fn page(&mut self, query: &Query) -> Result<Page, LinkError> {
            match query {
                Query::Journal {
                    project: Some(project),
                    unit: Some(unit),
                    before_seq: None,
                } if project == "p" && unit == "u" => Ok(Page::Journal(self.0.clone())),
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
    fn the_journal_page_is_mapped_and_a_refused_query_gives_none() {
        let line = |seq: u64, kind: &str, outcome: Option<&str>| JournalLine {
            seq,
            // 12:05 of the second day.
            at_ms: 129_900_000,
            kind: kind.to_owned(),
            project: "p".to_owned(),
            unit: Some("u".to_owned()),
            attempt: None,
            run: None,
            device: None,
            role: "executor".to_owned(),
            session: None,
            harness: None,
            model: None,
            outcome: outcome.map(str::to_owned),
            commit: None,
            package_version: None,
            cause: None,
            check: None,
            no_result_steps: Vec::new(),
        };
        let page = JournalPage {
            lines: vec![line(1, "started", None), line(2, "finished", Some("red"))],
            older: true,
            notes: Vec::new(),
            note_count: 0,
        };
        let source = Live::new(Box::new(OneJournal(page)));
        let mapped = |kind: &str, outcome: Option<&str>| JournalEntry {
            time: "12:05".to_owned(),
            kind: kind.to_owned(),
            role: "executor".to_owned(),
            outcome: outcome.map(str::to_owned),
            no_result_steps: Vec::new(),
        };
        let expected = UnitJournal {
            lines: vec![mapped("started", None), mapped("finished", Some("red"))],
            older: true,
        };
        assert_eq!(source.unit_journal("p", "u"), Some(expected));
        assert_eq!(source.unit_journal("p", "v"), None);
    }

    #[test]
    fn a_failed_query_gives_no_journal() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error.clone()), Err(error));
        assert_eq!(source.unit_journal("p", "u"), None);
    }
}
