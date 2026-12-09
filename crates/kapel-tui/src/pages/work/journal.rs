//! The lines under the attempt of a work: the journal of its unit, newest first (R-098, R-104, R-122).

use crate::data::processes::journal::{JournalEntry, UnitJournal};
use crate::draw::rows::{Row, Table, blank, c, cs, head, info, text};
use crate::text::t;
use crate::theme;

/// The heading, the events from the newest and a word on earlier ones; none is selectable.
/// A journal without lines gives nothing.
pub(super) fn lines(journal: &UnitJournal) -> Vec<Row> {
    if journal.lines.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![blank(), head(t("processes.unit_journal_head"))];
    rows.extend(journal.lines.iter().rev().flat_map(event));
    if journal.older {
        rows.push(text(t("processes.unit_journal_older")));
    }
    rows
}

/// The time and the kind of an event; its outcome, or else its role, at the right edge; then a line for
/// each no-result step.
fn event(entry: &JournalEntry) -> Vec<Row> {
    let last = entry.outcome.as_ref().unwrap_or(&entry.role);
    let table = Table::new(&[5], &[], 0);
    let head = info(vec![c(&entry.time), c(&entry.kind), cs(last, theme::dim())]).t(&table);
    let steps = entry.no_result_steps.iter().map(text);
    std::iter::once(head).chain(steps).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows::Kind;
    use crate::pages::processes::tests::drawn;
    use crate::shot::sample_app;

    /// The journal of the sample work that has one.
    fn sample() -> UnitJournal {
        let found = sample_app().source.unit_journal("crm-sync", "deals-report");
        found.expect("the sample has this journal")
    }

    #[test]
    fn the_events_are_shown_newest_first_with_outcome_or_role_at_the_right() {
        let rows = lines(&sample());
        let kinds: Vec<_> = rows.iter().map(|r| r.kind).collect();
        let expected = [Kind::Blank, Kind::Head, Kind::Info, Kind::Info, Kind::Info, Kind::Text];
        assert_eq!(kinds, expected);
        assert_eq!(rows[1].cells[0].text, t("processes.unit_journal_head"));
        assert_eq!(rows[5].cells[0].text, t("processes.unit_journal_older"));
        let shown = drawn(&rows);
        let ends = [
            ("12:02", "run queued", " checker"),
            ("11:58", "run finished", " failed"),
            ("11:40", "run started", " executor"),
        ];
        for (line, (time, kind, last)) in shown.iter().zip(ends) {
            assert!(line.trim_start().starts_with(time), "{line}");
            assert!(line.contains(kind) && line.ends_with(last), "{line}");
        }
    }

    #[test]
    fn the_closing_line_and_the_block_appear_only_when_there_is_something() {
        let mut journal = sample();
        journal.older = false;
        let rows = lines(&journal);
        assert_eq!(rows.last().map(|r| r.kind), Some(Kind::Info));
        journal.older = true;
        journal.lines.clear();
        assert!(lines(&journal).is_empty());
    }

    #[test]
    fn each_no_result_step_of_an_event_is_its_own_line() {
        let mut journal = sample();
        journal.lines[2].no_result_steps = vec!["mutants: x".to_owned(), "fmt: y".to_owned()];
        let rows = lines(&journal);
        // The newest event is first, after the blank and the heading.
        let at = 2;
        assert_eq!(rows[at].kind, Kind::Info);
        assert!(rows[at].cells.iter().any(|cell| cell.text == journal.lines[2].kind));
        assert_eq!((rows[at + 1].kind, rows[at + 2].kind), (Kind::Text, Kind::Text));
        assert!(rows[at + 1].cells[0].text.contains("mutants: x"));
        assert!(rows[at + 2].cells[0].text.contains("fmt: y"));
    }
}
