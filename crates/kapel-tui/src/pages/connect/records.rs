//! The Records tab of the connect page: the connection records of each project, the primary one marked (R-140).

use crate::app::App;
use crate::draw::rows::{Align, Kind, Row, Table, c, cols, cs, item, matches, row_text, text_cells};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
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

/// The project and the names it lists, the primary first, with the position of the selected record.
fn selected(app: &App, win: &Win) -> Option<(String, Vec<String>, usize)> {
    let mut left = win.sel;
    for project in app.source.projects() {
        let records = app.source.connection_records(&project.name);
        let rows = rows_of(&project.name, &records);
        let names: Vec<String> = records.iter().map(|r| r.name.clone()).collect();
        let shown = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.kind == Kind::Item && matches(&win.query, &row_text(row)));
        for (at, _) in shown {
            if left == 0 {
                return Some((project.name, names, at));
            }
            left -= 1;
        }
    }
    None
}

/// Sends the new list, the first of it the primary one, and shows the result or the refusal.
fn send(app: &mut App, project: &str, links: &[String]) {
    let Some(primary) = links.first() else {
        app.say(t("card.links_refused"));
        return;
    };
    match app.source.set_project_links(project, links, primary) {
        Ok(()) => app.say(fill("card.links_set", &[("count", &links.len().to_string())])),
        Err(_) => app.say(t("card.links_refused")),
    }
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
            hints: hints(&[
                ("↑↓", &t("connect.hint_select")),
                ("Enter", &t("card.hint_toggle")),
                ("p", &t("card.hint_primary")),
                ("a", &t("connect.hint_add")),
                ("/", &t("connect.hint_search")),
                ("Esc", &t("connect.hint_close")),
            ]),
            ..View::default()
        }
    }

    /// Enter drops the selected connection from the listing of its project.
    fn enter(&self, app: &mut App, win: &Win) {
        if let Some((project, mut names, at)) = selected(app, win) {
            drop(names.remove(at));
            send(app, &project, &names);
        }
    }

    /// `p` makes the selected connection primary; `a` opens the picker of the project's connections.
    fn action(&self, app: &mut App, win: &Win, key: char) {
        let Some((project, mut names, at)) = selected(app, win) else {
            return;
        };
        match key {
            'p' => names.swap(0, at),
            'a' => {
                app.open(Page::LinkPick(project));
                return;
            }
            _ => return,
        }
        send(app, &project, &names);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, render_text};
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

    fn listed(app: &App) -> Vec<String> {
        let records = app.source.connection_records("shop-bot");
        records.into_iter().map(|r| r.name).collect()
    }

    #[test]
    fn p_makes_primary_enter_drops_and_a_opens_the_picker() {
        let mut app = App::new(Box::new(crate::sample::Sample::default()));
        app.go(Page::Connect);
        press(
            &mut app,
            &[KeyCode::Right, KeyCode::Right, KeyCode::Down, KeyCode::Char('p')],
        );
        assert_eq!(listed(&app), ["claude-1", "claude-3", "claude-2"]);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(listed(&app), ["claude-1", "claude-2"]);
        press(&mut app, &[KeyCode::Char('a')]);
        assert_eq!(
            app.win().map(|w| w.page.clone()),
            Some(Page::LinkPick("shop-bot".to_owned()))
        );
    }

    #[test]
    fn a_project_without_a_listing_does_not_shift_the_selection() {
        let mut sample = crate::sample::Sample::default();
        sample.projects.add_creating("aaa-fresh", "Standard build");
        sample.projects.projects.rotate_right(1);
        let mut app = App::new(Box::new(sample));
        app.go(Page::Connect);
        press(
            &mut app,
            &[KeyCode::Right, KeyCode::Right, KeyCode::Down, KeyCode::Char('p')],
        );
        assert_eq!(listed(&app), ["claude-1", "claude-3", "claude-2"]);
    }

    #[test]
    fn a_refusal_is_shown_as_its_text() {
        let mut app = App::new(Box::new(crate::sample::Sample::default()));
        app.go(Page::Connect);
        let down = [KeyCode::Down; 3];
        press(&mut app, &[KeyCode::Right, KeyCode::Right]);
        press(&mut app, &down);
        press(&mut app, &[KeyCode::Enter]);
        let shown = render_text(&mut app, 120, 60);
        assert!(shown.contains(&t("card.links_refused")), "{shown}");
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
            let shown = render_text(&mut app, 120, 60);
            assert!(shown.contains(&t("connect.no_records")), "{shown}");
        }
        set_lang(Lang::Ru);
    }

    #[test]
    fn the_hints_name_the_keys_of_the_tab_and_not_open() {
        let mut app = App::new(Box::new(crate::sample::Sample::default()));
        app.go(Page::Connect);
        press(&mut app, &[KeyCode::Right, KeyCode::Right]);
        let shown = render_text(&mut app, 120, 60);
        for key in ["card.hint_toggle", "card.hint_primary", "connect.hint_add"] {
            assert!(shown.contains(&t(key)), "{key}: {shown}");
        }
        assert!(!shown.contains(&t("connect.hint_open")), "{shown}");
    }
}
