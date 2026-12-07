//! The form that adds a project a folder already holds: folder, device, connection, system (R-142).

use crate::app::App;
use crate::draw::rows::{Table, blank, c, cs, item};
use crate::draw::view::{View, hints};
use crate::pages::newproject::{DEVICE, NewProjectDraft, PRIMARY, SYSTEM, change, choice, why};
use crate::pages::{FolderTarget, Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

/// The steps changed with the arrows, after the folder, as the new project form names them.
const CHOICES: [usize; 3] = [DEVICE, PRIMARY, SYSTEM];
/// The position of the confirm row.
const CONFIRM: usize = CHOICES.len() + 1;

/// Sends the project of the draft; a refusal is said and leaves the form as it is.
fn add(app: &mut App) {
    let (draft, source) = (&app.pages.add_existing, app.source.as_ref());
    let (dir, device) = (draft.existing_folder(), draft.device_name(source));
    let connection = draft.primary_link(source).map(|link| link.id).unwrap_or_default();
    let system = draft.system_name(source);
    match app.source.add_existing(&dir, &device, &connection, &system) {
        Ok(()) => {
            app.pages.add_existing = NewProjectDraft::default();
            app.back();
            app.say(fill("projects.added", &[("folder", &dir)]));
        }
        Err(refusal) => app.say(why(&refusal, "projects.add_refused", "projects.add_refused_because")),
    }
}

/// The page.
pub struct AddExisting;

impl PageImpl for AddExisting {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("projects.add_crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let (draft, source) = (&app.pages.add_existing, app.source.as_ref());
        let link = draft.primary_link(source);
        let connection = link.map_or_else(|| t("newproject.no_connections"), |link| link.label());
        let steps = [
            ("newproject.step_folder", cs(draft.existing_folder(), theme::bright())),
            ("newproject.step_device", choice(draft.device_name(source))),
            ("newproject.step_primary", choice(connection)),
            ("newproject.step_system", choice(draft.system_name(source))),
        ];
        let table = Table::new(&[1], &[], 0);
        let numbered = steps.into_iter().enumerate();
        let mut rows: Vec<_> = numbered
            .map(|(at, (key, value))| item(vec![c((at + 1).to_string()), c(t(key)), value]).t(&table))
            .collect();
        rows.push(blank());
        rows.push(item(vec![c(""), cs(t("projects.add_confirm"), theme::bold())]).t(&table));
        let (step, back) = (t("newproject.hint_step"), t("newproject.hint_back"));
        let (key, does) = match win.sel {
            0 => ("→", t("newproject.hint_browse")),
            _ => ("←→", t("newproject.hint_choose")),
        };
        let enter = match win.sel {
            CONFIRM => t("projects.add_confirm"),
            _ => t("newproject.hint_next"),
        };
        View {
            rows,
            hints: hints(&[("↑↓", &step), (key, &does), ("Enter", &enter), ("Esc", &back)]),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        if win.sel == CONFIRM {
            add(app);
        }
    }

    fn clear_field(&self, app: &mut App, win: &Win) {
        if win.sel == 0 {
            app.pages.add_existing.folder = Some(String::new());
        }
    }

    fn form_key(&self, app: &mut App, win: &Win, key: KeyEvent) -> bool {
        let (draft, source) = (&mut app.pages.add_existing, app.source.as_ref());
        match (win.sel, key.code) {
            (0, KeyCode::Char(ch)) => draft.folder = Some(format!("{}{ch}", draft.existing_folder())),
            (0, KeyCode::Backspace) => {
                let mut dir = draft.existing_folder();
                dir.pop();
                draft.folder = Some(dir);
            }
            (0, KeyCode::Right) => app.open(Page::Folders(FolderTarget::Existing)),
            (at @ 1..CONFIRM, KeyCode::Left | KeyCode::Right) => {
                change(draft, source, CHOICES[at - 1], key.code == KeyCode::Right);
            }
            (at @ 0..CONFIRM, KeyCode::Enter) => {
                if let Some(w) = app.win_mut() {
                    w.sel = at + 1;
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Refusal;
    use crate::pages::newproject::tests::bare;
    use crate::shot::press;
    use std::rc::Rc;

    #[test]
    fn the_steps_are_walked_and_sent_and_a_refusal_keeps_the_form() {
        let mut source = bare();
        source.answer = Some(Refusal::Said("not a project".to_owned()));
        let asked = Rc::clone(&source.asked);
        let mut app = App::new(Box::new(source));
        app.go(Page::Projects);
        app.open(Page::AddExisting);
        press(&mut app, &[KeyCode::Char('x'), KeyCode::Enter]);
        press(
            &mut app,
            &[KeyCode::Right, KeyCode::Enter, KeyCode::Right, KeyCode::Enter],
        );
        press(&mut app, &[KeyCode::Right, KeyCode::Enter, KeyCode::Enter]);
        let draft = &app.pages.add_existing;
        let chosen = [&draft.device, &draft.primary, &draft.system].map(|v| v.clone().unwrap_or_default());
        assert!(chosen.iter().all(|value| !value.is_empty()), "{chosen:?}");
        assert_eq!(*asked.borrow(), [format!("~/workx|{}", chosen.join("|"))]);
        let said = fill("projects.add_refused_because", &[("reason", "not a project")]);
        assert_eq!(app.toast, Some(said));
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::AddExisting));
    }
}
