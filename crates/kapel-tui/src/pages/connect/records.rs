//! The Records tab of the connect page: the connection records of each project, the primary one marked (R-140).

use crate::app::App;
use crate::draw::rows::{Align, Row, Table, c, cols, cs, item, matches, row_text, text_cells};
use crate::draw::view::View;
use crate::pages::{PageImpl, Win};
use crate::text::t;
use crate::theme;
use kapel_link::ConnectionRecordRow;

fn table() -> Table {
    let mids = [12, 8, 11, 10, 12].map(|w| (w, Align::Left));
    Table::new(&[], &mids, 8)
}

/// The rows of one project: a record each, or one whole text row when it lists none.
fn rows_of(project: &str, records: &[ConnectionRecordRow]) -> Vec<Row> {
    if records.is_empty() {
        let line = format!("{project}  {}", t("connect.no_records"));
        return vec![text_cells(vec![cs(line, theme::dim())])];
    }
    let row = |record: &ConnectionRecordRow| {
        let mark = if record.primary {
            t("connect.primary_mark")
        } else {
            String::new()
        };
        let state = if record.connected {
            theme::bright()
        } else {
            theme::dim()
        };
        item(vec![
            c(project),
            c(&record.name),
            c(mark),
            c(&record.harness),
            c(&record.login),
            c(&record.device),
            cs(record.open_sessions.to_string(), state),
        ])
        .t(&table())
    };
    records.iter().map(row).collect()
}

/// The tab.
pub struct Records;

impl PageImpl for Records {
    fn view(&self, app: &App, win: &Win) -> View {
        let names = [
            t("connect.col_project"),
            t("connect.col_connection"),
            String::new(),
            t("connect.col_harness"),
            t("connect.col_login"),
            t("connect.col_device"),
            t("connect.col_sessions"),
        ];
        let mut rows = vec![cols(&table(), &names.each_ref().map(String::as_str))];
        for project in app.source.projects() {
            rows.extend(rows_of(&project.name, &app.source.connection_records(&project.name)));
        }
        rows.retain(|row| matches(&win.query, &row_text(row)));
        View {
            rows,
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Page;
    use crate::shot::{press, render_text, sample_app};
    use crate::text::{Lang, set_lang};
    use ratatui::crossterm::event::KeyCode;

    fn record(name: &str, primary: bool) -> ConnectionRecordRow {
        ConnectionRecordRow {
            name: name.to_owned(),
            harness: "Claude Code".to_owned(),
            login: "account 1".to_owned(),
            device: "pc".to_owned(),
            connected: true,
            primary,
            open_sessions: 2,
        }
    }

    #[test]
    fn a_record_is_one_row_and_only_the_primary_one_is_marked() {
        let rows = rows_of("shop", &[record("claude-1", true), record("claude-2", false)]);
        let texts: Vec<Vec<&str>> = rows
            .iter()
            .map(|r| r.cells.iter().map(|c| c.text.as_str()).collect())
            .collect();
        let mark = t("connect.primary_mark");
        assert_eq!(texts[0][..3], ["shop", "claude-1", mark.as_str()]);
        assert_eq!(texts[1][..3], ["shop", "claude-2", ""]);
    }

    #[test]
    fn a_project_without_a_listing_shows_the_full_line_in_both_locales() {
        for lang in [Lang::En, Lang::Ru] {
            set_lang(lang);
            let mut sample = crate::sample::Sample::default();
            sample.projects.add_creating("fresh", "Standard build");
            let mut app = App::new(Box::new(sample));
            app.go(Page::Connect);
            press(&mut app, &[KeyCode::Right, KeyCode::Right]);
            let shown = render_text(&mut app, 120, 24);
            assert!(shown.contains(&t("connect.no_records")), "{shown}");
        }
        set_lang(Lang::Ru);
    }
}
