//! The projects page: the list of projects with search and filter (R-120, R-122).

use crate::app::App;
use crate::data::projects::{ProjectRow, ProjectState};
use crate::draw::rows::{Align, Row, Table, c, cols, cs, item, matches, row_text};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// The filters in the order 'f' cycles them: all, active (not archived), archived.
const FILTERS: [&str; 3] = [
    "projects.filter_all",
    "projects.filter_active",
    "projects.filter_archived",
];

/// System, live sessions and main branch between the project name and the state.
fn table() -> Table {
    let mids = [(22, Align::Left), (8, Align::Right), (8, Align::Left)];
    Table::new(&[], &mids, 13)
}

fn row_of(project: &ProjectRow) -> Row {
    let (state, style) = match project.state {
        ProjectState::Active => ("projects.state_active", theme::text()),
        ProjectState::Creating => ("projects.state_creating", theme::bright()),
        ProjectState::Archived => ("projects.state_archived", theme::dim()),
    };
    let main = match project.main_green {
        Some(true) => t("projects.main_green"),
        Some(false) => t("projects.main_red"),
        None => String::new(),
    };
    let name_style = match project.state {
        ProjectState::Archived => theme::dim(),
        _ => theme::bright(),
    };
    item(vec![
        cs(&project.name, name_style),
        c(&project.system),
        c(project.sessions.to_string()),
        c(main),
        cs(t(state), style),
    ])
    .t(&table())
}

/// The projects that pass the filter and the search, each with its name and row.
fn shown(app: &App, win: &Win) -> Vec<(String, Row)> {
    let projects = app.source.projects().into_iter();
    let filtered = projects.filter(|p| match win.filter % FILTERS.len() {
        1 => p.state != ProjectState::Archived,
        2 => p.state == ProjectState::Archived,
        _ => true,
    });
    filtered
        .map(|p| {
            let row = row_of(&p);
            (p.name, row)
        })
        .filter(|(_, row)| matches(&win.query, &row_text(row)))
        .collect()
}

/// The page.
pub struct Projects;

impl PageImpl for Projects {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("projects.crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let names = [
            t("projects.col_project"),
            t("projects.col_system"),
            t("projects.col_sessions"),
            t("projects.col_main"),
            t("projects.col_state"),
        ];
        let mut rows = vec![cols(&table(), &names.each_ref().map(String::as_str))];
        rows.extend(shown(app, win).into_iter().map(|(_, row)| row));
        rows.push(item(vec![cs(t("projects.new"), theme::bright())]));
        let filter = t(FILTERS[win.filter % FILTERS.len()]);
        let label = fill("projects.filter", &[("filter", &filter)]);
        View {
            search: true,
            filter: Some(("f".to_owned(), label)),
            rows,
            hints: hints(&[
                ("↑↓", &t("projects.hint_select")),
                ("Enter", &t("projects.hint_open")),
                ("/", &t("projects.hint_search")),
                ("f", &t("projects.hint_filter")),
                ("o", &t("projects.hint_existing")),
                ("Esc", &t("projects.hint_close")),
            ]),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        // The position after the shown projects is the row of a new one.
        match shown(app, win).into_iter().nth(win.sel) {
            Some((name, _)) => app.open(Page::Project(name)),
            None => app.open(Page::NewProject),
        }
    }

    fn action(&self, app: &mut App, _win: &Win, key: char) {
        if key == 'o' {
            app.open(Page::AddExisting);
        } else if key == 'f'
            && let Some(w) = app.win_mut()
        {
            w.filter = (w.filter + 1) % FILTERS.len();
            w.sel = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{ctrl, press, render_text, sample_app, typed};
    use ratatui::crossterm::event::KeyCode;

    fn list() -> App {
        let mut app = sample_app();
        app.go(Page::Projects);
        app
    }

    #[test]
    fn rows_show_every_project_and_end_with_the_new_one() {
        let app = list();
        assert_eq!(app.title(), t("projects.crumb"));
        let rows = app.win().map(|w| Projects.view(&app, w).rows);
        let texts: Vec<Vec<String>> = rows
            .into_iter()
            .flatten()
            .skip(1)
            .map(|r| r.cells.into_iter().map(|c| c.text).collect())
            .collect();
        let names: Vec<_> = texts.iter().map(|cells| cells[0].clone()).collect();
        assert_eq!(names, ["shop-bot", "crm-sync", "kapel", &t("projects.new")]);
        let main = t("projects.main_green");
        let state = t("projects.state_active");
        assert_eq!(texts[0], ["shop-bot", "Standard build", "7", &main, &state]);
    }

    /// The filter label and the first cell of every selectable row of the top window.
    fn shown_labels(app: &App) -> (String, Vec<String>) {
        let view = app.win().map(|w| Projects.view(app, w)).unwrap_or_default();
        let items = view.rows.into_iter().skip(1);
        let labels = items.map(|r| r.cells[0].text.clone()).collect();
        (view.filter.map(|f| f.1).unwrap_or_default(), labels)
    }

    fn label(filter: &str) -> String {
        fill("projects.filter", &[("filter", &t(filter))])
    }

    #[test]
    fn f_cycles_all_active_archived() {
        let mut app = list();
        assert_eq!(app.source.archive_project("crm-sync"), Ok(()));
        let new = t("projects.new");
        let all = ["shop-bot", "crm-sync", "kapel", &new].map(str::to_owned);
        assert_eq!(shown_labels(&app), (label(FILTERS[0]), all.to_vec()));
        press(&mut app, &[KeyCode::Char('f')]);
        let active = ["shop-bot", "kapel", &new].map(str::to_owned);
        assert_eq!(shown_labels(&app), (label(FILTERS[1]), active.to_vec()));
        press(&mut app, &[KeyCode::Char('f')]);
        let archived = ["crm-sync", &new].map(str::to_owned);
        assert_eq!(shown_labels(&app), (label(FILTERS[2]), archived.to_vec()));
        press(&mut app, &[KeyCode::Char('f')]);
        assert_eq!(shown_labels(&app), (label(FILTERS[0]), all.to_vec()));
    }

    #[test]
    fn search_keeps_the_matching_rows_and_enter_opens_the_match() {
        let mut app = list();
        press(&mut app, &[KeyCode::Char('/')]);
        typed(&mut app, "CRM");
        let found = ["crm-sync".to_owned(), t("projects.new")];
        assert_eq!(shown_labels(&app).1, found);
        press(&mut app, &[KeyCode::Enter, KeyCode::Enter]);
        let top = app.win().map(|w| w.page.clone());
        assert_eq!(top, Some(Page::Project("crm-sync".to_owned())));
    }

    #[test]
    fn o_opens_the_add_existing_form() {
        let mut app = list();
        press(&mut app, &[KeyCode::Char('o')]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::AddExisting));
    }

    #[test]
    fn the_hints_line_shows_the_key_of_adding_an_existing_project() {
        let screen = render_text(&mut list(), 160, 45);
        let hint = format!("o {}", t("projects.hint_existing"));
        let close = t("projects.hint_close");
        let line = screen.lines().find(|l| l.contains(&hint));
        assert!(line.is_some_and(|l| l.contains(&close)), "{screen}");
    }

    #[test]
    fn enter_opens_the_card_on_its_first_tab() {
        let mut app = list();
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        let top = app.win().map(|w| (w.page.clone(), w.tab));
        assert_eq!(top, Some((Page::Project("crm-sync".to_owned()), 0)));
    }

    #[test]
    fn the_new_project_draft_survives_leaving_the_form() {
        let mut app = list();
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        typed(&mut app, "site");
        ctrl(&mut app, 'k');
        assert!(app.home && app.stack.is_empty());
        // The first item of the home menu is the projects page.
        press(&mut app, &[KeyCode::Enter, KeyCode::End, KeyCode::Enter]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::NewProject));
        assert_eq!(app.pages.new_project.name, "site");
    }
}
