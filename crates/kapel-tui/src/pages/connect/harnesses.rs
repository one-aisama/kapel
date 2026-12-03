//! The IDE tab of the connect page: the harness connections and the row to add one (R-120, R-122).

use crate::app::App;
use crate::data::card::LinkState;
use crate::data::harness::HarnessLink;
use crate::draw::rows::{Align, Row, Table, c, cols, cs, item, matches, row_text};
use crate::draw::view::View;
use crate::pages::{Page, PageImpl, Win};
use crate::text::t;
use crate::theme;

/// Account and model between the harness and its state.
fn table() -> Table {
    let mids = [(12, Align::Left), (8, Align::Left)];
    Table::new(&[], &mids, 15)
}

fn row_of(link: &HarnessLink) -> Row {
    let style = match link.state {
        LinkState::Connected => theme::bright(),
        LinkState::LimitUsed | LinkState::NoLogin => theme::text(),
        LinkState::Disconnected => theme::dim(),
    };
    item(vec![
        c(&link.harness),
        c(&link.account),
        c(&link.model),
        cs(link.state.label(), style),
    ])
    .t(&table())
}

/// The connections that pass the search, each with its id and row.
fn shown(app: &App, win: &Win) -> Vec<(String, Row)> {
    let links = app.source.links().into_iter();
    links
        .map(|link| {
            let row = row_of(&link);
            (link.id, row)
        })
        .filter(|(_, row)| matches(&win.query, &row_text(row)))
        .collect()
}

/// The tab.
pub struct Harnesses;

impl PageImpl for Harnesses {
    fn view(&self, app: &App, win: &Win) -> View {
        let names = [
            "connect.col_harness",
            "connect.col_account",
            "connect.col_model",
            "connect.col_state",
        ]
        .map(t);
        let mut rows = vec![cols(&table(), &names.each_ref().map(String::as_str))];
        rows.extend(shown(app, win).into_iter().map(|(_, row)| row));
        rows.push(item(vec![cs(t("connect.new_harness"), theme::bright())]));
        View {
            rows,
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        // The position after the shown connections is the row of a new one.
        match shown(app, win).into_iter().nth(win.sel) {
            Some((id, _)) => app.open(Page::Harness(id)),
            None => app.open(Page::HarnessNew),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, sample_app, typed};
    use ratatui::crossterm::event::KeyCode;

    /// The connect page on its IDE tab.
    fn page() -> App {
        let mut app = sample_app();
        app.go(Page::Connect);
        press(&mut app, &[KeyCode::Right]);
        app
    }

    #[test]
    fn rows_show_every_sample_connection_and_end_with_the_new_one() {
        let app = page();
        let view = app.win().map(|w| Harnesses.view(&app, w)).unwrap_or_default();
        let rows: Vec<Vec<String>> = view
            .rows
            .into_iter()
            .skip(1)
            .map(|r| r.cells.into_iter().map(|c| c.text).collect())
            .collect();
        assert_eq!(rows.len(), 7);
        let limit = LinkState::LimitUsed.label();
        assert_eq!(rows[0], ["Claude Code", "account 1", "opus", &limit]);
        let connected = LinkState::Connected.label();
        assert_eq!(rows[5], ["Grok Build", "account 1", "grok", &connected]);
        assert_eq!(rows[6], [t("connect.new_harness")]);
    }

    #[test]
    fn enter_opens_the_found_connection() {
        let mut app = page();
        press(&mut app, &[KeyCode::Char('/')]);
        typed(&mut app, "CODEX");
        press(&mut app, &[KeyCode::Enter, KeyCode::Down, KeyCode::Enter]);
        let link = Page::Harness("codex-2".to_owned());
        assert_eq!(app.win().map(|w| &w.page), Some(&link));
    }

    #[test]
    fn the_last_row_opens_the_new_connection_page() {
        let mut app = page();
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::HarnessNew));
    }
}
