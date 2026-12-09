//! The mapping of the journal page of the link to the journal of a project (R-104, R-107).

use kapel_link::{JournalLine, JournalPage, NoteLine};

use crate::data::journal::{ProjectEvent, ProjectJournal, ProjectNote};
use crate::live::devices::clock;

fn event(line: JournalLine) -> ProjectEvent {
    ProjectEvent {
        time: clock(line.at_ms),
        kind: line.kind,
        unit: line.unit,
        role: line.role,
        outcome: line.outcome,
        check: line.check,
    }
}

fn note(line: NoteLine) -> ProjectNote {
    ProjectNote {
        time: clock(line.at_ms),
        unit: line.unit,
        file: line.file,
        what: line.what,
    }
}

/// The journal of the page, its lines in the order of the page.
pub(super) fn project_journal(page: JournalPage) -> ProjectJournal {
    ProjectJournal {
        lines: page.lines.into_iter().map(event).collect(),
        older: page.older,
        notes: page.notes.into_iter().map(note).collect(),
        note_count: page.note_count,
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError, Page};

    use super::*;
    use crate::data::card::CardSource;
    use crate::live::tests::live;

    #[test]
    fn the_journal_page_is_mapped_with_the_units_and_a_failed_link_gives_none() {
        let line = |unit: Option<&str>, outcome: Option<&str>| JournalLine {
            seq: 1,
            // 12:05 of the second day.
            at_ms: 129_900_000,
            kind: "finished".to_owned(),
            project: "p".to_owned(),
            unit: unit.map(str::to_owned),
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
            check: outcome.map(|_| "fmt".to_owned()),
            no_result_steps: Vec::new(),
        };
        let page = JournalPage {
            lines: vec![line(Some("U-1"), Some("red")), line(None, None)],
            older: true,
            notes: vec![NoteLine {
                at_ms: 129_900_000,
                unit: Some("U-1".to_owned()),
                file: "a.rs".to_owned(),
                what: "split".to_owned(),
            }],
            note_count: 4,
        };
        let shown = live(Ok(Page::Journal(page)), Ok(Done { seq: None }))
            .0
            .project_journal("p");
        let event = |unit: Option<&str>, outcome: Option<&str>| ProjectEvent {
            time: "12:05".to_owned(),
            kind: "finished".to_owned(),
            unit: unit.map(str::to_owned),
            role: "executor".to_owned(),
            outcome: outcome.map(str::to_owned),
            check: outcome.map(|_| "fmt".to_owned()),
        };
        let expected = ProjectJournal {
            lines: vec![event(Some("U-1"), Some("red")), event(None, None)],
            older: true,
            notes: vec![ProjectNote {
                time: "12:05".to_owned(),
                unit: Some("U-1".to_owned()),
                file: "a.rs".to_owned(),
                what: "split".to_owned(),
            }],
            note_count: 4,
        };
        assert_eq!(shown, Some(expected));
        let down = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let failed = live(Err(down.clone()), Err(down)).0;
        assert_eq!(failed.project_journal("p"), None);
    }
}
