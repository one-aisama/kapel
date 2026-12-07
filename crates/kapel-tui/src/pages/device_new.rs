//! The new device form and the check of the device it describes (R-125).

use crate::app::App;
use crate::data::Refusal;
use crate::data::devices::{DeviceCheck, DeviceDraft};
use crate::draw::rows::{Row, blank, c, cs, head, item, kv, kv_styled, text};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::{fill, t};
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
/// The position of the check row, after the fields.
const CHECK: usize = LABELS.len();
/// The position of the connect row, shown only after a check.
const CONNECT: usize = CHECK + 1;
/// The position of the SSH key, which starts with the default path.
const KEY: usize = 3;
const KEY_DEFAULT: &str = "~/.ssh/id_ed25519";

/// The fields of the new device form.
#[derive(Default)]
pub struct DeviceForm {
    /// Empty until the first edit: every field then still has its initial text.
    pub fields: Vec<String>,
    /// What the check found; any edit of a field drops it.
    pub checked: Option<DeviceCheck>,
}

impl DeviceForm {
    /// The text of the field at this position.
    fn value(&self, at: usize) -> &str {
        let initial = if at == KEY { KEY_DEFAULT } else { "" };
        self.fields.get(at).map_or(initial, String::as_str)
    }

    /// The field at this position, to be changed.
    fn edit(&mut self, at: usize) -> Option<&mut String> {
        self.checked = None;
        if self.fields.len() < LABELS.len() {
            self.fields = (0..LABELS.len()).map(|i| self.value(i).to_owned()).collect();
        }
        self.fields.get_mut(at)
    }

    /// What is entered, as the source takes it.
    fn draft(&self) -> DeviceDraft {
        let own = |at| self.value(at).to_owned();
        DeviceDraft {
            name: own(0),
            address: own(ADDRESS),
            user: own(2),
            key: own(KEY),
            work_folder: own(4),
        }
    }
}

/// What the check found: the device, then every needed program with its mark.
fn found_rows(check: &DeviceCheck) -> Vec<Row> {
    let mut rows = vec![
        head(t("connect.head_checked")),
        kv(&t("connect.device_os"), &check.os),
        kv(&t("connect.device_memory"), &check.memory),
        kv(&t("connect.device_processor"), &check.processor),
        blank(),
        head(t("connect.device_programs")),
    ];
    rows.extend(check.programs.iter().map(|(name, found)| {
        let (mark, style) = if *found {
            ("✓", theme::bright())
        } else {
            ("✗", theme::dim())
        };
        kv_styled(name, mark, style)
    }));
    rows.push(text(t("connect.check_missing_hint")));
    rows
}

/// The words of a refusal: the reason of the core when it gave one.
fn why(key: &str, refusal: Refusal) -> String {
    match refusal {
        Refusal::Said(reason) => fill(&format!("{key}_why"), &[("reason", &reason)]),
        _ => t(key),
    }
}

/// Connects the checked device and leaves the form; a refusal keeps the form.
fn connect(app: &mut App) {
    if let Err(refusal) = app.source.connect_device(&app.pages.device_form.draft()) {
        app.say(why("connect.connect_refused", refusal));
        return;
    }
    app.pages.device_form = DeviceForm::default();
    app.back();
    app.say(t("connect.connected"));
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
        rows.push(blank());
        rows.push(item(vec![cs(t("connect.check"), theme::bold())]));
        rows.push(blank());
        match &app.pages.device_form.checked {
            Some(check) => {
                rows.extend(found_rows(check));
                rows.push(blank());
                rows.push(item(vec![cs(t("connect.connect"), theme::bold())]));
            }
            None => rows.push(text(t("connect.check_hint"))),
        }
        let hints = if win.sel < CHECK {
            hints(&[
                ("↑↓", &t("connect.hint_field")),
                (&t("connect.key_text"), &t("connect.hint_input")),
                ("Enter", &t("connect.hint_next")),
                ("Esc", &t("connect.hint_back")),
            ])
        } else {
            hints(&[
                ("↑↓", &t("connect.hint_select")),
                ("Enter", &t("connect.hint_run")),
                ("Esc", &t("connect.hint_back")),
            ])
        };
        View {
            rows,
            hints,
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        if win.sel == CONNECT && app.pages.device_form.checked.is_some() {
            connect(app);
        }
        if win.sel != CHECK {
            return;
        }
        let found = app.source.check_device(&app.pages.device_form.draft());
        app.pages.device_form.checked = match found {
            Ok(check) => Some(check),
            Err(refusal) => {
                app.say(why("connect.check_refused", refusal));
                None
            }
        };
    }

    fn clear_field(&self, app: &mut App, win: &Win) {
        if win.sel < CHECK
            && let Some(field) = app.pages.device_form.edit(win.sel)
        {
            field.clear();
        }
    }

    fn form_key(&self, app: &mut App, win: &Win, key: KeyEvent) -> bool {
        let at = win.sel;
        if at >= CHECK {
            return false;
        }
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
    fn enter_moves_on_down_to_the_check_row() {
        let mut app = form();
        for text in ["box", "box.local", "builder"] {
            typed(&mut app, text);
            press(&mut app, &[KeyCode::Enter]);
        }
        press(&mut app, &[KeyCode::Enter]);
        typed(&mut app, "~/work");
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(values(&app), ["box", "box.local", "builder", KEY_DEFAULT, "~/work"]);
        assert_eq!(app.win().map(|w| (&w.page, w.sel)), Some((&Page::DeviceNew, CHECK)));
    }

    #[test]
    fn a_click_only_selects_the_field() {
        let mut app = form();
        render_text(&mut app, 160, 48);
        assert!(click(&mut app, Hit::Row(2)));
        assert_eq!(app.win().map(|w| (&w.page, w.sel)), Some((&Page::DeviceNew, 2)));
        assert!(app.pages.device_form.fields.is_empty());
    }

    #[test]
    fn the_check_shows_what_it_found() {
        let mut app = form();
        render_text(&mut app, 160, 48);
        assert!(click(&mut app, Hit::Row(CHECK)));
        let frame = render_text(&mut app, 160, 48);
        for text in ["Linux", "32 GB", "8 cores", "git", "socat", "✓", "✗"] {
            assert!(frame.contains(text), "{text}");
        }
        assert!(!frame.contains(&t("connect.check_hint")));
    }

    fn names(app: &App) -> Vec<String> {
        app.source.devices().into_iter().map(|d| d.name).collect()
    }

    #[test]
    fn there_is_no_connect_before_the_check() {
        let mut app = form();
        let before = names(&app);
        assert!(!render_text(&mut app, 160, 48).contains(&t("connect.connect")));
        assert!(!click(&mut app, Hit::Row(CONNECT)));
        if let Some(win) = app.win().cloned() {
            DeviceNew.enter(&mut app, &Win { sel: CONNECT, ..win });
        }
        assert_eq!(names(&app), before);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::DeviceNew));
    }

    #[test]
    fn connect_adds_the_device_and_goes_back() {
        let mut app = sample_app();
        app.go(Page::Connect);
        app.open(Page::DeviceNew);
        typed(&mut app, "build-box");
        render_text(&mut app, 160, 48);
        assert!(click(&mut app, Hit::Row(CHECK)));
        render_text(&mut app, 160, 48);
        assert!(click(&mut app, Hit::Row(CONNECT)));
        assert_eq!(names(&app).last().map(String::as_str), Some("build-box"));
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Connect));
        assert!(app.pages.device_form.fields.is_empty());
        assert!(app.pages.device_form.checked.is_none());
        assert_eq!(app.toast, Some(t("connect.connected")));
    }

    #[test]
    fn an_edit_drops_the_check() {
        let mut app = form();
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        assert!(app.pages.device_form.checked.is_some());
        press(&mut app, &[KeyCode::Up]);
        typed(&mut app, "w");
        assert!(app.pages.device_form.checked.is_none());
        let frame = render_text(&mut app, 160, 48);
        assert!(!frame.contains("8 cores"));
        assert!(frame.contains(&t("connect.check_hint")));
    }
}
