//! The Journal tab of the project card: all events of the project, newest first (R-104, R-107).

use crate::app::App;
use crate::data::journal::{ProjectEvent, ProjectJournal};
use crate::draw::rows::{Align, Row, Table, c, cs, head, info, text};
use crate::draw::view::View;
use crate::pages::{Page, PageImpl, Win};
use crate::text::t;
use crate::theme;

/// The time, the kind and the unit of an event; its outcome, or else its role, at the right edge.
fn event(entry: &ProjectEvent) -> Row {
    let last = entry.outcome.as_ref().unwrap_or(&entry.role);
    let unit = entry.unit.as_deref().unwrap_or("—");
    let table = Table::new(&[5], &[(8, Align::Left)], 0);
    info(vec![c(&entry.time), c(&entry.kind), c(unit), cs(last, theme::dim())]).t(&table)
}

/// The heading and the events from the newest, a word on earlier ones; or a text when none.
fn lines(journal: Option<&ProjectJournal>) -> Vec<Row> {
    let mut rows = vec![head(t("card.head_events"))];
    match journal {
        Some(j) if !j.lines.is_empty() => {
            rows.extend(j.lines.iter().rev().map(event));
            if j.older {
                rows.push(text(t("card.events_older")));
            }
        }
        _ => rows.push(text(t("card.no_events"))),
    }
    rows
}

/// The tab.
pub struct Journal;

impl PageImpl for Journal {
    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Project(name) = &win.page else {
            return View::default();
        };
        View {
            rows: lines(app.source.project_journal(name).as_ref()),
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows::Kind;
    use crate::pages::processes::tests::drawn;
    use crate::shot::{press, render_grid, sample_app};
    use ratatui::crossterm::event::KeyCode;

    /// An event of a stub journal.
    fn stub(time: &str, unit: Option<&str>, outcome: Option<&str>) -> ProjectEvent {
        ProjectEvent {
            time: time.to_owned(),
            kind: "run".to_owned(),
            unit: unit.map(str::to_owned),
            role: "checker".to_owned(),
            outcome: outcome.map(str::to_owned),
        }
    }

    #[test]
    fn the_sample_events_are_newest_first_with_kind_unit_and_the_right_value() {
        let journal = sample_app().source.project_journal("shop-bot");
        let rows = lines(journal.as_ref());
        let kinds: Vec<_> = rows.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [Kind::Head, Kind::Info, Kind::Info, Kind::Info, Kind::Text]);
        assert_eq!(rows[4].cells[0].text, t("card.events_older"));
        let shown = drawn(&rows);
        let ends = [
            ("10:05", "started", "U-13", "executor"),
            ("09:42", "finished", "U-12", "green"),
            ("09:10", "started", "U-12", "executor"),
        ];
        for (line, (time, kind, unit, last)) in shown.iter().zip(ends) {
            assert!(line.trim_start().starts_with(time), "{line}");
            assert!(line.contains(kind) && line.contains(unit), "{line}");
            assert!(line.ends_with(last), "{line}");
        }
    }

    #[test]
    fn a_stub_without_events_shows_the_text_and_one_event_shows_no_older_line() {
        let empty = ProjectJournal {
            lines: Vec::new(),
            older: true,
        };
        assert_eq!(lines(Some(&empty))[1].cells[0].text, t("card.no_events"));
        assert_eq!(lines(None).len(), 2);
        let one = ProjectJournal {
            lines: vec![stub("08:00", None, None)],
            older: false,
        };
        let rows = lines(Some(&one));
        assert_eq!(rows.last().map(|r| r.kind), Some(Kind::Info));
        assert!(drawn(&rows)[0].ends_with("checker"));
    }

    #[test]
    fn switching_to_the_journal_tab_keeps_the_window() {
        let mut app = sample_app();
        app.project_page("shop-bot", 5);
        render_grid(&mut app, 160, 48);
        let first = app.marks.win;
        press(&mut app, &[KeyCode::Right]);
        render_grid(&mut app, 160, 48);
        assert_eq!(app.win().map(|w| w.tab), Some(6));
        assert_eq!(app.marks.win, first);
    }
}
