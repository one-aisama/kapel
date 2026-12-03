//! The systems page: the list of systems with the projects using each, search and a new one (R-120, R-122).

use crate::app::App;
use crate::data::systems::SystemInfo;
use crate::draw::rows::{Row, cs, item, matches, row_text};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// The name of a system and, at the right edge, who uses it.
fn row_of(system: &SystemInfo) -> Row {
    let name_style = if system.archived { theme::dim() } else { theme::bright() };
    let state = if system.archived {
        cs(t("systems.state_archived"), theme::dim())
    } else if system.used_by.is_empty() {
        cs(t("systems.state_unused"), theme::dim())
    } else {
        let projects = system.used_by.join(", ");
        let text = fill("systems.state_used", &[("projects", &projects)]);
        cs(text, theme::text())
    };
    item(vec![cs(&system.name, name_style), state])
}

/// The systems that pass the search, each with its name and row.
fn shown(app: &App, win: &Win) -> Vec<(String, Row)> {
    let systems = app.source.systems().into_iter();
    systems
        .map(|system| {
            let row = row_of(&system);
            (system.name, row)
        })
        .filter(|(_, row)| matches(&win.query, &row_text(row)))
        .collect()
}

/// The page.
pub struct Systems;

impl PageImpl for Systems {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("systems.crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let mut rows: Vec<Row> = shown(app, win).into_iter().map(|(_, row)| row).collect();
        rows.push(item(vec![cs(t("systems.new"), theme::bright())]));
        View {
            search: true,
            rows,
            hints: hints(&[
                ("↑↓", &t("systems.hint_select")),
                ("Enter", &t("systems.hint_open")),
                ("/", &t("systems.hint_search")),
                ("Esc", &t("systems.hint_close")),
            ]),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        // The position after the shown systems is the row of a new one.
        match shown(app, win).into_iter().nth(win.sel) {
            Some((name, _)) => app.open(Page::System(name)),
            None => match app.source.start_system_session(None) {
                Ok(id) => app.open_session(&id),
                Err(_) => app.say(t("systems.start_refused")),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::sessions::Place;
    use crate::shot::{press, sample_app, typed};
    use crate::source::Offline;
    use ratatui::crossterm::event::KeyCode;

    fn list() -> App {
        let mut app = sample_app();
        app.go(Page::Systems);
        app
    }

    /// The cell texts of every row of the top window.
    fn texts(app: &App) -> Vec<Vec<String>> {
        let view = app.win().map(|w| Systems.view(app, w)).unwrap_or_default();
        let rows = view.rows.into_iter();
        rows.map(|r| r.cells.into_iter().map(|c| c.text).collect()).collect()
    }

    fn used(projects: &str) -> String {
        fill("systems.state_used", &[("projects", projects)])
    }

    #[test]
    fn rows_show_who_uses_each_system_and_end_with_the_new_one() {
        let mut app = list();
        assert_eq!(app.title(), t("systems.crumb"));
        let standard = ["Standard build".to_owned(), used("shop-bot, kapel")];
        let quick = ["Quick fixes".to_owned(), used("crm-sync")];
        let new = vec![t("systems.new")];
        assert_eq!(texts(&app), [standard.to_vec(), quick.to_vec(), new]);
        assert_eq!(app.source.archive_project("crm-sync"), Ok(()));
        assert_eq!(texts(&app)[1][1], t("systems.state_unused"));
        assert_eq!(app.source.archive_system("Quick fixes"), Ok(()));
        assert_eq!(texts(&app)[1][1], t("systems.state_archived"));
    }

    #[test]
    fn search_keeps_the_matching_rows_and_enter_opens_the_match() {
        let mut app = list();
        press(&mut app, &[KeyCode::Char('/')]);
        typed(&mut app, "QUICK");
        assert_eq!(texts(&app).len(), 2);
        press(&mut app, &[KeyCode::Enter, KeyCode::Enter]);
        let page = Page::System("Quick fixes".to_owned());
        assert_eq!(app.win().map(|w| &w.page), Some(&page));
    }

    #[test]
    fn the_last_row_starts_a_system_session_and_opens_it() {
        let mut app = list();
        let before = app.source.sessions().len();
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        assert_eq!(app.source.sessions().len(), before + 1);
        assert!(app.stack.is_empty() && !app.home);
        assert_eq!(app.cur_session().map(|s| s.place), Some(Place::System));
    }

    #[test]
    fn a_refused_new_session_keeps_the_list_and_says_so() {
        let mut app = App::new(Box::new(Offline));
        app.go(Page::Systems);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Systems));
        assert_eq!(app.toast, Some(t("systems.start_refused")));
    }
}
