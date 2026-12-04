//! The new connection page: the harnesses with their account counts; Enter adds an account (R-125).

use crate::app::App;
use crate::draw::rows::{Row, Table, blank, c, cols, item, text};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::{fill, t};

/// The position of the IDE tab on the connect page.
const IDE_TAB: usize = 1;

/// The column names, then one selectable row per harness with the number of its accounts.
fn kind_rows(app: &App) -> Vec<Row> {
    let table = Table::new(&[], &[], 14);
    let names = [t("connect.col_harness"), t("connect.col_accounts")];
    let mut rows = vec![cols(&table, &names.each_ref().map(String::as_str))];
    let links = app.source.links();
    rows.extend(app.source.harness_kinds().into_iter().map(|kind| {
        let count = links.iter().filter(|l| l.harness == kind).count();
        item(vec![c(kind), c(count.to_string())]).t(&table)
    }));
    rows
}

/// Connects one more account of the harness and returns to the IDE tab; a refusal keeps the page.
fn connect(app: &mut App, kind: &str) {
    if app.source.connect_harness(kind, "").is_err() {
        app.say(t("connect.account_refused"));
        return;
    }
    let added = app.source.links().into_iter().rfind(|l| l.harness == kind);
    app.back();
    if let Some(win) = app.win_mut() {
        win.tab = IDE_TAB;
    }
    if let Some(link) = added {
        app.say(fill("connect.account_added", &[("link", &link.label())]));
    }
}

/// The page.
pub struct HarnessNew;

impl PageImpl for HarnessNew {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("connect.account_crumb")
    }

    fn view(&self, app: &App, _win: &Win) -> View {
        let mut rows = kind_rows(app);
        rows.extend([blank(), text(t("connect.account_note"))]);
        View {
            rows,
            hints: hints(&[
                ("↑↓", &t("connect.hint_select")),
                ("Enter", &t("connect.hint_connect")),
                ("Esc", &t("connect.hint_back")),
            ]),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        if let Some(kind) = app.source.harness_kinds().into_iter().nth(win.sel) {
            connect(app, &kind);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Page;
    use crate::shot::{press, render_text, sample_app};
    use ratatui::crossterm::event::KeyCode;

    /// The new connection page, opened from the IDE tab.
    fn page() -> App {
        let mut app = sample_app();
        app.go(Page::Connect);
        press(&mut app, &[KeyCode::Right, KeyCode::End, KeyCode::Enter]);
        app
    }

    /// Each harness row as its name and count.
    fn counts(app: &App) -> Vec<Vec<String>> {
        let rows = kind_rows(app).into_iter().skip(1);
        rows.map(|r| r.cells.into_iter().map(|c| c.text).collect()).collect()
    }

    #[test]
    fn every_harness_shows_its_account_count() {
        let mut app = page();
        let expected = [["Claude Code", "3"], ["Codex", "2"], ["Grok Build", "1"]];
        assert_eq!(counts(&app), expected);
        let frame = render_text(&mut app, 160, 48);
        for key in ["connect.account_crumb", "connect.col_accounts", "connect.account_note"] {
            assert!(frame.contains(&t(key)), "{key}: {frame}");
        }
    }

    #[test]
    fn enter_adds_an_account_and_returns_to_the_ide_tab() {
        let mut app = page();
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        assert_eq!(app.win().map(|w| (&w.page, w.tab)), Some((&Page::Connect, IDE_TAB)));
        let label = "Codex · account 3";
        assert_eq!(app.toast, Some(fill("connect.account_added", &[("link", label)])));
        let added = app.source.links().pop().map(|l| l.label());
        assert_eq!(added.as_deref(), Some(label));
        assert_eq!(counts(&app)[1], ["Codex", "3"]);
        assert!(render_text(&mut app, 160, 48).contains("account 3"));
    }
}
