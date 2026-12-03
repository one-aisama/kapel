//! The state of the new device form.

use crate::app::App;
use crate::draw::rows::{c, cs, item, text};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::t;
use crate::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

/// The labels of the fields, in their order.
const LABELS: [&str; 5] = [
    "connect.new_name",
    "connect.device_address",
    "connect.device_user",
    "connect.device_key",
    "connect.new_folder",
];
/// The position of the address, which has a hint line under it.
const ADDRESS: usize = 1;
/// The position of the SSH key, which starts with the default path.
const KEY: usize = 3;
const KEY_DEFAULT: &str = "~/.ssh/id_ed25519";

/// The fields of the new device form.
#[derive(Default)]
pub struct DeviceForm {
    /// Empty until the first edit: every field then still has its initial text.
    pub fields: Vec<String>,
}

impl DeviceForm {
    /// The text of the field at this position.
    fn value(&self, at: usize) -> &str {
        let initial = if at == KEY { KEY_DEFAULT } else { "" };
        self.fields.get(at).map_or(initial, String::as_str)
    }

    /// The field at this position, to be changed.
    fn edit(&mut self, at: usize) -> Option<&mut String> {
        if self.fields.len() < LABELS.len() {
            self.fields = (0..LABELS.len()).map(|i| self.value(i).to_owned()).collect();
        }
        self.fields.get_mut(at)
    }
}

/// The page.
pub struct DeviceNew;

impl PageImpl for DeviceNew {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("connect.new_crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let mut rows = Vec::new();
        for (at, label) in LABELS.iter().enumerate() {
            let cursor = if win.sel == at { "▏" } else { "" };
            let value = format!("{}{cursor}", app.pages.device_form.value(at));
            rows.push(item(vec![c(t(label)), cs(value, theme::bright())]));
            if at == ADDRESS {
                rows.push(text(t("connect.new_address_hint")));
            }
        }
        View {
            rows,
            hints: hints(&[
                ("↑↓", &t("connect.hint_field")),
                (&t("connect.key_text"), &t("connect.hint_input")),
                ("Enter", &t("connect.hint_next")),
                ("Esc", &t("connect.hint_back")),
            ]),
            ..View::default()
        }
    }

    fn form_key(&self, app: &mut App, win: &Win, key: KeyEvent) -> bool {
        let at = win.sel;
        match key.code {
            KeyCode::Char(ch) => {
                if let Some(field) = app.pages.device_form.edit(at) {
                    field.push(ch);
                }
            }
            KeyCode::Backspace => {
                if let Some(field) = app.pages.device_form.edit(at) {
                    field.pop();
                }
            }
            KeyCode::Enter => {
                if let Some(w) = app.win_mut() {
                    w.sel = (at + 1).min(LABELS.len() - 1);
                }
            }
            _ => return false,
        }
        true
    }

    /// A click only selects the field.
    fn row_click(&self, _app: &mut App, _win: &Win, _row: usize) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::hit::Hit;
    use crate::pages::Page;
    use crate::shot::{click, press, render_text, sample_app, typed};

    fn form() -> App {
        let mut app = sample_app();
        app.go(Page::DeviceNew);
        app
    }

    fn values(app: &App) -> [&str; 5] {
        [0, 1, 2, 3, 4].map(|at| app.pages.device_form.value(at))
    }

    #[test]
    fn typing_fills_the_selected_field() {
        let mut app = form();
        assert_eq!(values(&app), ["", "", "", KEY_DEFAULT, ""]);
        typed(&mut app, "boxx/?");
        press(&mut app, &[KeyCode::Backspace, KeyCode::Backspace, KeyCode::Backspace]);
        press(
            &mut app,
            &[KeyCode::Down, KeyCode::Down, KeyCode::Down, KeyCode::Backspace],
        );
        let key = &KEY_DEFAULT[..KEY_DEFAULT.len() - 1];
        assert_eq!(values(&app), ["box", "", "", key, ""]);
        let frame = render_text(&mut app, 160, 48);
        assert!(frame.contains("box") && frame.contains(&format!("{key}▏")));
        assert!(frame.contains(&t("connect.new_address_hint")));
    }

    #[test]
    fn enter_moves_on_and_stays_on_the_last_field() {
        let mut app = form();
        for text in ["box", "box.local", "builder"] {
            typed(&mut app, text);
            press(&mut app, &[KeyCode::Enter]);
        }
        press(&mut app, &[KeyCode::Enter]);
        typed(&mut app, "~/work");
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(values(&app), ["box", "box.local", "builder", KEY_DEFAULT, "~/work"]);
        assert_eq!(app.win().map(|w| (&w.page, w.sel)), Some((&Page::DeviceNew, 4)));
    }

    #[test]
    fn a_click_only_selects_the_field() {
        let mut app = form();
        render_text(&mut app, 160, 48);
        assert!(click(&mut app, Hit::Row(2)));
        assert_eq!(app.win().map(|w| (&w.page, w.sel)), Some((&Page::DeviceNew, 2)));
        assert!(app.pages.device_form.fields.is_empty());
    }
}
