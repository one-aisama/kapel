//! The new session panel: what a session starts with, or the number of one to continue (R-004).

use crate::app::App;
use crate::data::work::SessionDraft;
use crate::draw::rows::{Row, Table, blank, c, cs, item};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::source::Source;
use crate::text::t;
use crate::theme;

/// The positions of the rows named in code; the start row is the last one.
const PROJECT: usize = 0;
const ROLE: usize = 3;
const EFFORT: usize = 5;
const PERMISSIONS: usize = 6;
const NUMBER: usize = 8;
const START: usize = 9;

/// The fields of the panel.
#[derive(Default)]
pub struct NewSessionForm {
    pub draft: SessionDraft,
    /// The number of a session to continue; empty for a new session.
    pub number: String,
}

/// The draft a session of the project starts with; an empty one when the source knows none.
fn defaults(source: &dyn Source, project: &str) -> SessionDraft {
    let empty = || SessionDraft {
        project: project.to_owned(),
        ..SessionDraft::default()
    };
    source.session_defaults(project).unwrap_or_else(empty)
}

/// Opens the panel for the project, with the cursor on the start row.
pub fn open(app: &mut App, project: &str) {
    app.pages.new_session = NewSessionForm {
        draft: defaults(app.source.as_ref(), project),
        number: String::new(),
    };
    app.open(Page::NewSession);
    if let Some(w) = app.win_mut() {
        w.sel = START;
    }
}

/// Whether the value of the row is one of a fixed choice.
fn chosen(row: usize) -> bool {
    matches!(row, PROJECT | ROLE | EFFORT | PERMISSIONS)
}

/// The fields in their order, then the start row.
fn form_rows(form: &NewSessionForm, selected: usize) -> Vec<Row> {
    let draft = &form.draft;
    let fields = [
        ("work.new_project", &draft.project),
        ("work.new_device", &draft.device),
        ("work.new_folder", &draft.folder),
        ("work.new_role", &draft.role),
        ("work.new_model", &draft.model),
        ("work.new_effort", &draft.effort),
        ("work.new_permissions", &draft.permissions),
        ("work.new_message", &draft.message),
        ("work.new_number", &form.number),
    ];
    let table = Table::new(&[], &[], 0);
    let mut rows = Vec::new();
    for (at, (key, value)) in fields.into_iter().enumerate() {
        let cursor = if at == selected { "▏" } else { "" };
        let value = if chosen(at) {
            cs(format!("‹ {value} ›"), theme::bright())
        } else if at == NUMBER && value.is_empty() && at != selected {
            cs(t("work.new_number_empty"), theme::dim())
        } else {
            cs(format!("{value}{cursor}"), theme::bright())
        };
        rows.push(item(vec![c(t(key)), value]).t(&table));
    }
    rows.push(blank());
    rows.push(item(vec![cs(t("work.new_start"), theme::bold())]).t(&table));
    rows
}

/// The page.
pub struct NewSession;

impl PageImpl for NewSession {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("work.new_crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let (step, back) = (t("newproject.hint_step"), t("newproject.hint_back"));
        View {
            rows: form_rows(&app.pages.new_session, win.sel),
            hints: hints(&[("↑↓", &step), ("Esc", &back)]),
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{render_text, sample_app};

    #[test]
    fn open_gives_a_draft_of_the_project_with_the_cursor_on_the_start_row() {
        let mut app = sample_app();
        open(&mut app, "shop-bot");
        let win = app.win().map(|w| (w.page.clone(), w.sel));
        assert_eq!(win, Some((Page::NewSession, START)));
        assert_eq!(app.pages.new_session.draft.project, "shop-bot");
        assert_eq!(app.pages.new_session.number, "");
        let view = NewSession.view(&app, &Win::new(Page::NewSession));
        assert_eq!(view.selectable(), START + 1);
        let shown = render_text(&mut app, 160, 48);
        for key in ["work.new_project", "work.new_number_empty", "work.new_start"] {
            assert!(shown.contains(&t(key)), "{key}: {shown}");
        }
    }
}
