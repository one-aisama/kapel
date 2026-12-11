//! The Journal tab of the project card: all events of the project, newest first (R-104, R-107).

use crate::app::{App, Edit, EditKind};
use crate::data::journal::{ProjectEvent, ProjectJournal, ProjectNote};
use crate::draw::rows::{Align, Row, Table, blank, c, cs, head, item, text};
use crate::draw::view::View;
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// The time, the kind with the check and the unit of an event; its outcome, or else its role, at the right edge.
fn event(entry: &ProjectEvent) -> Row {
    let last = entry.outcome.as_ref().unwrap_or(&entry.role);
    let unit = entry.unit.as_deref().unwrap_or("—");
    let table = Table::new(&[5], &[(8, Align::Left)], 0);
    let kind = match &entry.check {
        Some(check) => format!("{} · {check}", entry.kind),
        None => entry.kind.clone(),
    };
    item(vec![c(&entry.time), c(kind), c(unit), cs(last, theme::dim())]).t(&table)
}

/// The time and the unit of a note, then its file and words.
fn note(entry: &ProjectNote) -> Row {
    let unit = entry.unit.as_deref().unwrap_or("—");
    let words = format!("{}: {}", entry.file, entry.what);
    let table = Table::new(&[5, 8], &[], 0);
    item(vec![c(&entry.time), c(unit), c(&words)]).t(&table)
}

/// The notes in the order of the source and a word on earlier ones; nothing when there are none.
fn notes(journal: &ProjectJournal) -> Vec<Row> {
    if journal.notes.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![head(t("card.head_notes"))];
    rows.extend(journal.notes.iter().map(note));
    if journal.note_count > journal.notes.len() as u64 {
        rows.push(text(t("card.notes_older")));
    }
    rows.push(blank());
    rows
}

/// The notes, then the heading and the events from the newest, a word on earlier ones; or a text when none.
fn lines(journal: Option<&ProjectJournal>) -> Vec<Row> {
    let mut rows = journal.map(notes).unwrap_or_default();
    rows.push(head(t("card.head_events")));
    match journal {
        Some(j) if !j.lines.is_empty() => {
            rows.extend(j.lines.iter().rev().map(event));
            if j.older {
                // Selectable, so that the list can scroll down to it.
                rows.push(item(vec![cs(t("card.events_older"), theme::dim())]));
            }
        }
        _ => rows.push(text(t("card.no_events"))),
    }
    rows
}

/// Marks the entry of the open set that holds the check being marked; no job name starts with it.
const PENDING: char = '\n';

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

    fn enter(&self, app: &mut App, win: &Win) {
        let Page::Project(name) = &win.page else {
            return;
        };
        let Some(journal) = app.source.project_journal(name) else {
            return;
        };
        // The selectable rows are the notes, then the events from the newest.
        let Some(at) = win.sel.checked_sub(journal.notes.len()) else {
            return;
        };
        let Some(check) = journal.lines.into_iter().rev().nth(at).and_then(|e| e.check) else {
            return;
        };
        // The window keeps the check while the owner types, as new events may move the rows.
        if let Some(top) = app.win_mut() {
            top.open.retain(|entry| !entry.starts_with(PENDING));
            top.open.insert(format!("{PENDING}{check}"));
        }
        // The tab has one text entry, so the kind only has to exist.
        app.edit = Some(Edit {
            kind: EditKind::Remark,
            // The finished words are not a key, so they are shown as they are.
            label: fill("card.check_reason_entry", &[("check", &check)]),
            text: String::new(),
        });
    }

    fn commit_edit(&self, app: &mut App, win: &Win, _kind: EditKind, text: &str) {
        let pending = win.open.iter().find_map(|entry| entry.strip_prefix(PENDING));
        let (Page::Project(name), Some(check)) = (&win.page, pending) else {
            return;
        };
        if let Some(top) = app.win_mut() {
            top.open.retain(|entry| !entry.starts_with(PENDING));
        }
        let reason = text.trim();
        if reason.is_empty() {
            return;
        }
        match app.source.mark_not_helped(name, check, reason) {
            Ok(()) => app.say(fill("card.check_marked", &[("check", check)])),
            Err(_) => app.say(t("card.check_mark_refused")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::body::body;
    use crate::draw::modal::Marks;
    use crate::draw::rows::Kind;
    use crate::draw::window::Frame;
    use crate::pages::processes::tests::drawn;
    use crate::shot::{press, render_grid, sample_app};
    use ratatui::buffer::Buffer;
    use ratatui::crossterm::event::KeyCode;
    use ratatui::layout::Rect;

    /// An event of a stub journal.
    fn stub(time: &str, unit: Option<&str>, outcome: Option<&str>) -> ProjectEvent {
        ProjectEvent {
            time: time.to_owned(),
            kind: "run".to_owned(),
            unit: unit.map(str::to_owned),
            role: "checker".to_owned(),
            outcome: outcome.map(str::to_owned),
            check: None,
        }
    }

    #[test]
    fn the_sample_events_are_newest_first_with_kind_unit_and_the_right_value() {
        let journal = sample_app().source.project_journal("shop-bot");
        let rows = lines(journal.as_ref());
        let kinds: Vec<_> = rows.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [Kind::Head, Kind::Item, Kind::Item, Kind::Item, Kind::Item]);
        assert!(drawn(&rows)[1].contains("finished · style"));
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
            notes: Vec::new(),
            note_count: 0,
        };
        assert_eq!(lines(Some(&empty))[1].cells[0].text, t("card.no_events"));
        assert_eq!(lines(None).len(), 2);
        let one = ProjectJournal {
            lines: vec![stub("08:00", None, None)],
            older: false,
            notes: Vec::new(),
            note_count: 0,
        };
        let rows = lines(Some(&one));
        assert_eq!(rows.last().map(|r| r.kind), Some(Kind::Item));
        assert!(drawn(&rows)[0].ends_with("checker"));
    }

    #[test]
    fn two_notes_stand_above_the_events_in_the_given_order() {
        let entry = |time: &str, file: &str| ProjectNote {
            time: time.to_owned(),
            unit: Some("U-7".to_owned()),
            file: file.to_owned(),
            what: "split".to_owned(),
        };
        let mut journal = ProjectJournal {
            lines: Vec::new(),
            older: false,
            notes: vec![entry("11:00", "b.rs"), entry("10:00", "a.rs")],
            note_count: 2,
        };
        let rows = lines(Some(&journal));
        assert_eq!(rows[0].cells[0].text, t("card.head_notes"));
        let shown = drawn(&rows[..3]);
        for (line, (time, words)) in shown.iter().zip([("11:00", "b.rs: split"), ("10:00", "a.rs: split")]) {
            assert!(line.contains(time) && line.contains("U-7"), "{line}");
            assert!(line.contains(words), "{line}");
        }
        assert_eq!(rows[4].cells[0].text, t("card.head_events"));
        journal.note_count = 3;
        assert_eq!(lines(Some(&journal))[3].cells[0].text, t("card.notes_older"));
    }

    #[test]
    fn enter_on_a_check_asks_a_reason_and_marks_it() {
        let mut app = sample_app();
        app.project_page("shop-bot", 6);
        press(&mut app, &[KeyCode::Enter]);
        assert!(app.edit.is_none(), "the newest event has no check");
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        let label = app.edit.as_ref().map(|e| e.label.as_str());
        let prompt = fill("card.check_reason_entry", &[("check", "style")]);
        assert!(prompt.contains("style"), "{prompt}");
        assert_eq!(label, Some(prompt.as_str()));
        press(&mut app, &[KeyCode::Char('x'), KeyCode::Enter]);
        assert_eq!(app.toast, Some(fill("card.check_marked", &[("check", "style")])));
    }

    #[test]
    fn marking_a_check_keeps_the_opened_jobs() {
        let mut app = sample_app();
        app.project_page("shop-bot", 6);
        let job = "shop-bot/209".to_owned();
        if let Some(top) = app.win_mut() {
            top.open.insert(job.clone());
        }
        for reason in ['x', ' '] {
            press(
                &mut app,
                &[KeyCode::Down, KeyCode::Enter, KeyCode::Char(reason), KeyCode::Enter],
            );
            let open = app.win().map(|w| w.open.iter().cloned().collect::<Vec<_>>());
            assert_eq!(open, Some(vec![job.clone()]));
            press(&mut app, &[KeyCode::Up]);
        }
    }

    #[test]
    fn a_blank_reason_sends_nothing() {
        let mut app = sample_app();
        app.project_page("shop-bot", 6);
        press(
            &mut app,
            &[KeyCode::Down, KeyCode::Enter, KeyCode::Char(' '), KeyCode::Enter],
        );
        assert!(app.edit.is_none());
        assert_eq!(app.toast, None);
    }

    #[test]
    fn enter_on_a_journal_without_checks_does_nothing() {
        let mut app = sample_app();
        app.project_page("no-such-project", 6);
        press(&mut app, &[KeyCode::Enter]);
        assert!(app.edit.is_none());
    }

    #[test]
    fn a_long_journal_with_one_check_scrolls_to_its_last_event() {
        let mut lines_of: Vec<_> = (0..40).map(|k| stub(&format!("00:{k:02}"), None, None)).collect();
        lines_of[39].check = Some("style".to_owned());
        let journal = ProjectJournal {
            lines: lines_of,
            older: false,
            notes: Vec::new(),
            note_count: 0,
        };
        let view = View {
            rows: lines(Some(&journal)),
            ..View::default()
        };
        let area = Rect::new(0, 0, 60, 8);
        let mut buf = Buffer::empty(area);
        let frame = Frame { cx0: 1, cx1: 58 };
        let last = view.nav_count() - 1;
        body(
            &mut buf,
            &frame,
            area,
            &view,
            (last, 0),
            &mut Vec::new(),
            &mut Marks::default(),
        );
        let shown: String = buf.content.iter().map(|cell| cell.symbol()).collect();
        assert!(shown.contains("00:00"), "{shown}");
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
