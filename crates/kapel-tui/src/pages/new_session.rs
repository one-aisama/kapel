//! The new session panel: what a session starts with, or the number of one to continue (R-004).

use crate::app::App;
use crate::data::work::SessionDraft;
use crate::draw::rows::{Row, Table, blank, c, cs, item};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::source::Source;
use crate::text::t;
use crate::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// The positions of the rows; the start row is the last one.
const PROJECT: usize = 0;
const DEVICE: usize = 1;
const FOLDER: usize = 2;
const ROLE: usize = 3;
const MODEL: usize = 4;
const EFFORT: usize = 5;
const PERMISSIONS: usize = 6;
const MESSAGE: usize = 7;
const NUMBER: usize = 8;
const START: usize = 9;
/// The values of the rows with a fixed choice.
const ROLES: &[&str] = &["center", "executor", "reviewer"];
const EFFORTS: &[&str] = &["low", "medium", "high", "max"];
const MODES: &[&str] = &["default", "accept_edits", "plan", "bypass"];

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

/// The text of a typed row.
fn field(form: &mut NewSessionForm, row: usize) -> Option<&mut String> {
    match row {
        DEVICE => Some(&mut form.draft.device),
        FOLDER => Some(&mut form.draft.folder),
        MODEL => Some(&mut form.draft.model),
        MESSAGE => Some(&mut form.draft.message),
        NUMBER => Some(&mut form.number),
        _ => None,
    }
}

/// The one after `current` among `all`, or before it, round the ends; none of an empty list.
fn neighbour(mut all: Vec<String>, current: &str, forward: bool) -> Option<String> {
    if !forward {
        all.reverse();
    }
    let next = all.iter().position(|one| one == current).map_or(0, |at| at + 1);
    all.iter().cycle().nth(next).cloned()
}

/// Changes the choice of a row; another project brings its own defaults.
fn change(app: &mut App, row: usize, forward: bool) {
    let (draft, source) = (&mut app.pages.new_session.draft, app.source.as_ref());
    let fixed = |all: &[&str]| all.iter().map(|&one| one.to_owned()).collect();
    let (all, value): (Vec<String>, &mut String) = match row {
        PROJECT => {
            let names = source.projects().into_iter().map(|p| p.name);
            if let Some(next) = neighbour(names.collect(), &draft.project, forward) {
                *draft = defaults(source, &next);
            }
            return;
        }
        ROLE => (fixed(ROLES), &mut draft.role),
        EFFORT => (fixed(EFFORTS), &mut draft.effort),
        _ => (fixed(MODES), &mut draft.permissions),
    };
    if let Some(next) = neighbour(all, value, forward) {
        *value = next;
    }
}

/// Whether the row is changed with the left and right arrows.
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
        let (step, choose) = (t("newproject.hint_step"), t("newproject.hint_choose"));
        let back = t("newproject.hint_back");
        let mut pairs = vec![("↑↓", &*step)];
        if chosen(win.sel) {
            pairs.push(("←→", &*choose));
        }
        pairs.push(("Esc", &*back));
        View {
            rows: form_rows(&app.pages.new_session, win.sel),
            hints: hints(&pairs),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, _win: &Win) {
        let form = &app.pages.new_session;
        let done = if form.number.is_empty() {
            app.source.start_session(&form.draft)
        } else {
            app.source.continue_session(&form.number, &form.draft.message)
        };
        match done {
            Ok(id) => {
                app.pages.new_session = NewSessionForm::default();
                app.open_session(&id);
            }
            Err(_) => app.say(t("work.new_refused")),
        }
    }

    fn clear_field(&self, app: &mut App, win: &Win) {
        if let Some(text) = field(&mut app.pages.new_session, win.sel) {
            text.clear();
        }
    }

    fn form_key(&self, app: &mut App, win: &Win, key: KeyEvent) -> bool {
        let command = key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Left | KeyCode::Right if chosen(win.sel) => {
                change(app, win.sel, key.code == KeyCode::Right);
            }
            code => {
                let Some(text) = field(&mut app.pages.new_session, win.sel) else {
                    return false;
                };
                match code {
                    // A Ctrl or Alt combination is not text of a field.
                    KeyCode::Char(_) if command => {}
                    KeyCode::Char(ch) => text.push(ch),
                    KeyCode::Backspace => {
                        text.pop();
                    }
                    _ => return false,
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Refusal;
    use crate::data::projects::{ProjectRow, ProjectState};
    use crate::data::sessions::tests::session;
    use crate::data::sessions::{Place, SessionInfo};
    use crate::data::work::WorkSource;
    use crate::shot::{ctrl, press, render_text, sample_app, typed};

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

    #[test]
    fn typing_and_backspace_edit_the_text_of_the_typed_rows() {
        let mut app = sample_app();
        open(&mut app, "shop-bot");
        let mut expected = app.pages.new_session.draft.clone();
        press(&mut app, &[KeyCode::Home, KeyCode::Down]);
        typed(&mut app, "s?");
        press(&mut app, &[KeyCode::Backspace]);
        ctrl(&mut app, 'x');
        app.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT));
        press(&mut app, &[KeyCode::Down]);
        typed(&mut app, "/w");
        press(&mut app, &[KeyCode::Down, KeyCode::Down]);
        typed(&mut app, "m");
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Down]);
        typed(&mut app, "go");
        press(&mut app, &[KeyCode::Down]);
        typed(&mut app, "12");
        press(&mut app, &[KeyCode::Backspace]);
        expected.device.push('s');
        expected.folder.push_str("/w");
        expected.model.push('m');
        expected.message.push_str("go");
        assert_eq!(app.pages.new_session.draft, expected);
        assert_eq!(app.pages.new_session.number, "1");
        // A row without text leaves the key to the common handling.
        press(&mut app, &[KeyCode::Home]);
        typed(&mut app, "?");
        assert!(app.help);
        assert_eq!(app.pages.new_session.draft, expected);
    }

    /// A stand-in source with two projects, each with its own defaults. It starts only the
    /// defaults of project "one" and continues only session "7" with the message "go".
    struct Standing;

    impl crate::data::work::WorkSource for Standing {
        fn session_defaults(&self, project: &str) -> Option<SessionDraft> {
            Some(SessionDraft {
                project: project.to_owned(),
                device: format!("{project}-device"),
                role: "center".to_owned(),
                effort: "high".to_owned(),
                permissions: "default".to_owned(),
                ..SessionDraft::default()
            })
        }

        fn start_session(&mut self, draft: &SessionDraft) -> Result<String, Refusal> {
            let known = self.session_defaults("one");
            let taken = known.as_ref() == Some(draft);
            taken.then(|| "started".to_owned()).ok_or(Refusal::Invalid)
        }

        fn continue_session(&mut self, id: &str, text: &str) -> Result<String, Refusal> {
            let taken = (id, text) == ("7", "go");
            taken.then(|| "continued".to_owned()).ok_or(Refusal::NotFound)
        }
    }

    impl crate::data::projects::ProjectsSource for Standing {
        fn projects(&self) -> Vec<ProjectRow> {
            let row = |name: &str| ProjectRow {
                name: name.to_owned(),
                system: String::new(),
                sessions: 0,
                main_green: None,
                state: ProjectState::Active,
            };
            vec![row("one"), row("two")]
        }
    }

    impl crate::data::sessions::SessionsSource for Standing {
        fn sessions(&self) -> Vec<SessionInfo> {
            let one = |id| session(id, Place::Central, None);
            vec![one("started"), one("continued")]
        }
    }
    impl crate::data::notices::NoticeSource for Standing {}
    impl crate::data::card::CardSource for Standing {}
    impl crate::data::newproject::NewProjectSource for Standing {}
    impl crate::data::processes::ProcessSource for Standing {}
    impl crate::data::devices::DeviceSource for Standing {}
    impl crate::data::harness::HarnessSource for Standing {}
    impl crate::data::systems::SystemsSource for Standing {}
    impl crate::data::norms::NormsSource for Standing {}
    impl crate::data::settings::SettingsSource for Standing {}

    #[test]
    fn arrows_change_the_choices_and_another_project_brings_its_defaults() {
        let mut app = App::new(Box::new(Standing));
        open(&mut app, "one");
        let arrows = |app: &App| {
            let win = app.win()?;
            Some(NewSession.view(app, win).hints.iter().any(|(key, _)| key == "←→"))
        };
        assert_eq!(arrows(&app), Some(false));
        press(&mut app, &[KeyCode::Home]);
        assert_eq!(arrows(&app), Some(true));
        let own = |name: &str| Standing.session_defaults(name);
        // Round both ends of the two projects; an edit does not survive another project.
        for (key, name) in [(KeyCode::Right, "two"), (KeyCode::Right, "one"), (KeyCode::Left, "two")] {
            app.pages.new_session.draft.message = "typed".to_owned();
            press(&mut app, &[key]);
            assert_eq!(Some(&app.pages.new_session.draft), own(name).as_ref());
        }
        let mut expected = app.pages.new_session.draft.clone();
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Down]);
        assert_eq!(arrows(&app), Some(true));
        press(&mut app, &[KeyCode::Left]);
        assert_eq!(app.pages.new_session.draft.role, "reviewer");
        press(&mut app, &[KeyCode::Right, KeyCode::Right]);
        expected.role = "executor".to_owned();
        assert_eq!(app.pages.new_session.draft, expected);
        press(
            &mut app,
            &[KeyCode::Down, KeyCode::Down, KeyCode::Right, KeyCode::Right],
        );
        assert_eq!(arrows(&app), Some(true));
        assert_eq!(app.pages.new_session.draft.effort, "low");
        press(&mut app, &[KeyCode::Left, KeyCode::Left, KeyCode::Left]);
        expected.effort = "medium".to_owned();
        assert_eq!(app.pages.new_session.draft, expected);
        press(&mut app, &[KeyCode::Down, KeyCode::Left]);
        assert_eq!(arrows(&app), Some(true));
        assert_eq!(app.pages.new_session.draft.permissions, "bypass");
        press(&mut app, &[KeyCode::Right, KeyCode::Right]);
        expected.permissions = "accept_edits".to_owned();
        assert_eq!(app.pages.new_session.draft, expected);
        press(&mut app, &[KeyCode::Right]);
        assert_eq!(app.pages.new_session.draft.permissions, "plan");
    }

    #[test]
    fn one_enter_after_open_starts_with_the_defaults_and_opens_the_session() {
        let mut app = App::new(Box::new(Standing));
        open(&mut app, "one");
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(app.session.as_deref(), Some("started"));
        assert!(app.win().is_none() && !app.home);
        assert_eq!(app.pages.new_session.draft, SessionDraft::default());
    }

    #[test]
    fn a_continue_number_continues_that_session() {
        let mut app = App::new(Box::new(Standing));
        open(&mut app, "one");
        app.pages.new_session.draft.message = "go".to_owned();
        press(&mut app, &[KeyCode::End, KeyCode::Up]);
        typed(&mut app, "7");
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(app.session.as_deref(), Some("continued"));
        assert!(app.win().is_none());
        assert_eq!(app.pages.new_session.number, "");
    }

    #[test]
    fn a_refusal_keeps_the_page_and_says_so() {
        let mut app = App::new(Box::new(Standing));
        open(&mut app, "two");
        let draft = app.pages.new_session.draft.clone();
        // From the first row: Enter starts on any row.
        press(&mut app, &[KeyCode::Home, KeyCode::Enter]);
        assert_eq!(app.toast, Some(t("work.new_refused")));
        assert_ne!(t("work.new_refused"), "work.new_refused");
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::NewSession));
        assert_eq!(app.pages.new_session.draft, draft);
        assert_eq!(app.session, None);
    }
}
