//! The projects page: the list of projects and the row of a new one (R-120, R-122).

use crate::app::App;
use crate::data::projects::{ProjectRow, ProjectState};
use crate::draw::rows::{Align, Row, Table, c, cols, cs, item};
use crate::draw::view::{View, hints};
use crate::pages::newproject::NewProjectDraft;
use crate::pages::{Page, PageImpl, Win};
use crate::text::t;
use crate::theme;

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
    let main = if project.main_green {
        "projects.main_green"
    } else {
        "projects.main_red"
    };
    let name_style = match project.state {
        ProjectState::Archived => theme::dim(),
        _ => theme::bright(),
    };
    item(vec![
        cs(&project.name, name_style),
        c(&project.system),
        c(project.sessions.to_string()),
        c(t(main)),
        cs(t(state), style),
    ])
    .t(&table())
}

/// The page.
pub struct Projects;

impl PageImpl for Projects {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("projects.crumb")
    }

    fn view(&self, app: &App, _win: &Win) -> View {
        let names = [
            t("projects.col_project"),
            t("projects.col_system"),
            t("projects.col_sessions"),
            t("projects.col_main"),
            t("projects.col_state"),
        ];
        let mut rows = vec![cols(&table(), &names.each_ref().map(String::as_str))];
        rows.extend(app.source.projects().iter().map(row_of));
        rows.push(item(vec![cs(t("projects.new"), theme::bright())]));
        View {
            rows,
            hints: hints(&[
                ("↑↓", &t("projects.hint_select")),
                ("Enter", &t("projects.hint_open")),
                ("Esc", &t("projects.hint_close")),
            ]),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        // The position after the last project is the row of a new one.
        match app.source.projects().into_iter().nth(win.sel) {
            Some(project) => app.open(Page::Project(project.name)),
            None => {
                app.pages.new_project = NewProjectDraft::default();
                app.open(Page::NewProject);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, sample_app};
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

    #[test]
    fn enter_opens_the_card_on_its_first_tab() {
        let mut app = list();
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        let top = app.win().map(|w| (w.page.clone(), w.tab));
        assert_eq!(top, Some((Page::Project("crm-sync".to_owned()), 0)));
    }

    #[test]
    fn the_last_row_starts_a_new_project_with_an_empty_draft() {
        let mut app = list();
        app.pages.new_project.name.push_str("old");
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::NewProject));
        assert!(app.pages.new_project.name.is_empty());
    }
}
