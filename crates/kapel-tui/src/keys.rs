//! Keys of the interface: the global ones and those of the open window (R-121).

use crate::app::App;
use crate::layout::latin;
use crate::pages::{Page, Win, implementation};
use crate::screen::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

impl App {
    /// One key press.
    pub fn handle_key(&mut self, key: KeyEvent) {
        self.armed = self.confirm.take();
        self.toast = None;
        if self.help {
            self.help = false;
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        // A Ctrl combination is a command, so it is read by the place of its key (R-128).
        let code = match key.code {
            KeyCode::Char(c) if ctrl => KeyCode::Char(latin(c)),
            code => code,
        };
        match code {
            KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::Char('k') if ctrl => self.go_home(),
            KeyCode::Char('w') if ctrl => self.go(Page::Notices),
            KeyCode::Char('s') if ctrl => self.open_switch(),
            KeyCode::Char('r') if ctrl && self.waiting.is_some() => self.start_core(),
            KeyCode::F(1) => self.help = true,
            KeyCode::Left if alt => self.switch_session(-1),
            KeyCode::Right if alt => self.switch_session(1),
            KeyCode::Char('u') if ctrl && self.stack.is_empty() => {
                self.input.clear();
                self.slash_sel = 0;
            }
            _ if self.stack.is_empty() => input::key(self, key),
            _ => self.modal_key(KeyEvent { code, ..key }),
        }
    }

    /// A key for the top window; text entry modes come first.
    fn modal_key(&mut self, key: KeyEvent) {
        let Some(win) = self.win().cloned() else {
            return;
        };
        let page = implementation(&win.page);
        // A character with Ctrl is never text; Ctrl+U clears what is being typed.
        if let KeyCode::Char(c) = key.code
            && key.modifiers.contains(KeyModifiers::CONTROL)
        {
            if c == 'u' {
                if let Some(edit) = self.edit.as_mut() {
                    edit.text.clear();
                } else if !win.searching {
                    page.clear_field(self, &win);
                } else if let Some(w) = self.win_mut() {
                    w.query.clear();
                    w.sel = 0;
                    w.line = 0;
                }
            }
            return;
        }
        if let Some(edit) = self.edit.as_mut() {
            match key.code {
                KeyCode::Esc => self.edit = None,
                KeyCode::Enter => {
                    if let Some(done) = self.edit.take() {
                        page.commit_edit(self, &win, done.kind, &done.text);
                    }
                }
                KeyCode::Backspace => {
                    edit.text.pop();
                }
                KeyCode::Char(c) => edit.text.push(c),
                _ => {}
            }
            return;
        }
        if page.form_key(self, &win, key) {
            return;
        }
        if win.searching {
            if let Some(w) = self.win_mut() {
                search_key(w, key.code);
            }
            return;
        }
        // This view only counts rows: what the last draw showed stays what a key is bound to.
        let seen = self.seen_notices.borrow().clone();
        let view = page.view(self, &win);
        *self.seen_notices.borrow_mut() = seen;
        let (rows, tabs) = (view.nav_count(), view.tabs.len());
        match key.code {
            KeyCode::Esc => match self.win_mut() {
                Some(w) if !w.query.is_empty() => w.query.clear(),
                Some(w) if w.peek => w.peek = false,
                _ => self.back(),
            },
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
                if self.scroll_line(key.code, win.line) => {}
            KeyCode::Up => self.select(win.sel.min(rows - 1) + rows - 1, rows),
            KeyCode::Down => self.select(win.sel.min(rows - 1) + 1, rows),
            KeyCode::PageUp | KeyCode::Home => self.select(0, rows),
            KeyCode::PageDown | KeyCode::End => self.select(rows - 1, rows),
            KeyCode::Tab | KeyCode::Right if tabs > 0 => self.step_tab(1, tabs),
            KeyCode::BackTab | KeyCode::Left if tabs > 0 => self.step_tab(tabs - 1, tabs),
            KeyCode::Enter => page.enter(self, &win),
            KeyCode::Char('/') if view.search => {
                if let Some(w) = self.win_mut() {
                    w.searching = true;
                }
            }
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char(c) => page.action(self, &win, latin(c)),
            _ => {}
        }
    }

    /// Moves inside the selected item when it is taller than the list: by a line for the arrows,
    /// by a page of lines for the page keys. False when the item does not scroll that way, so
    /// the key moves to another item.
    pub(crate) fn scroll_line(&mut self, code: KeyCode, line: usize) -> bool {
        let (over, page) = (self.marks.over, self.marks.page.max(1));
        let to = match code {
            KeyCode::Down if line < over => line + 1,
            KeyCode::PageDown if line < over => (line + page).min(over),
            KeyCode::Up if line > 0 && over > 0 => line.min(over) - 1,
            KeyCode::PageUp if line > 0 && over > 0 => line.min(over).saturating_sub(page),
            _ => return false,
        };
        if let Some(w) = self.win_mut() {
            w.line = to;
        }
        true
    }

    /// Puts the cursor on a position, counted round the rows.
    fn select(&mut self, at: usize, rows: usize) {
        if let Some(w) = self.win_mut() {
            w.sel = at % rows;
            w.line = 0;
        }
    }

    /// Moves forward through the tabs, round the end, and resets the selection.
    fn step_tab(&mut self, step: usize, tabs: usize) {
        if let Some(w) = self.win_mut() {
            w.tab = (w.tab + step) % tabs;
            w.sel = 0;
            w.line = 0;
        }
    }
}

/// A key while the search query of a window is typed.
fn search_key(win: &mut Win, code: KeyCode) {
    match code {
        KeyCode::Esc => {
            win.query.clear();
            win.searching = false;
        }
        KeyCode::Enter | KeyCode::Down | KeyCode::Up => {
            win.searching = false;
            win.sel = 0;
            win.line = 0;
        }
        KeyCode::Backspace => {
            win.query.pop();
        }
        KeyCode::Char(c) => {
            win.query.push(c);
            win.sel = 0;
            win.line = 0;
        }
        _ => {}
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::app::{Edit, EditKind};
    use crate::shot::{ctrl, press as press_all, render_text, sample_app, typed};
    use crate::source::Offline;
    use crate::text::t;

    /// The text as the same keys type it in the Russian layout.
    pub(crate) fn russian(text: &str) -> String {
        let (russian, keys) = (t("keys.ru_row"), t("keys.latin_row"));
        let of = |c| keys.chars().zip(russian.chars()).find(|&(key, _)| key == c);
        text.chars().map(|c| of(c).map_or(c, |(_, r)| r)).collect()
    }

    /// Brings a sample app to the page of a case.
    type Open = fn(&mut App);

    /// The frame and the quit flag after the page's keys.
    fn outcome(open: Open, keys: &str, with_ctrl: bool) -> (String, bool) {
        let mut app = sample_app();
        open(&mut app);
        if with_ctrl {
            keys.chars().for_each(|c| ctrl(&mut app, c));
        } else {
            typed(&mut app, keys);
        }
        (render_text(&mut app, 160, 48), app.quit)
    }

    #[test]
    fn the_letter_keys_of_five_pages_work_in_the_russian_layout() {
        let release: Open = |app| {
            app.go(Page::Notices);
            press_all(app, &[KeyCode::Down]);
        };
        let cases: [(Open, &str, bool); 8] = [
            (|app| app.go(Page::Projects), "f", false),
            (release, "y", false),
            (release, "n", false),
            (|app| app.project_page("crm-sync", 0), "a", false),
            (|app| app.project_page("crm-sync", 0), "aa", false),
            (|app| app.go(Page::Sessions), "w", true),
            (|app| app.go(Page::Settings), "k", true),
            (|app| app.go(Page::Settings), "s", true),
        ];
        for (open, keys, with_ctrl) in cases {
            let expected = outcome(open, keys, with_ctrl);
            assert_ne!(expected, outcome(open, "", false), "{keys} does nothing");
            assert_eq!(outcome(open, &russian(keys), with_ctrl), expected, "{keys}");
        }
        assert!(outcome(|_| {}, &russian("c"), true).1);
    }

    #[test]
    fn typed_text_keeps_its_characters() {
        let text = russian("fyna");
        let mut app = sample_app();
        typed(&mut app, &text);
        assert_eq!(app.input, text);
        app.go(Page::Projects);
        typed(&mut app, "/");
        typed(&mut app, &text);
        assert_eq!(app.win().map(|w| w.query.clone()), Some(text));
    }

    #[test]
    fn ctrl_u_clears_the_entry_and_no_ctrl_character_is_typed() {
        let mut app = sample_app();
        let both = |app: &mut App| {
            typed(app, "ab");
            ctrl(app, 'x');
        };
        both(&mut app);
        assert_eq!(app.input, "ab");
        ctrl(&mut app, 'u');
        assert_eq!(app.input, "");

        app.go(Page::Projects);
        typed(&mut app, "/");
        both(&mut app);
        let query = |app: &App| app.win().map(|w| w.query.clone());
        assert_eq!(query(&app).as_deref(), Some("ab"));
        ctrl(&mut app, 'u');
        assert_eq!(query(&app).as_deref(), Some(""));

        app.edit = Some(Edit {
            kind: EditKind::NewFolder,
            label: String::new(),
            text: String::new(),
        });
        both(&mut app);
        let entry = |app: &App| app.edit.as_ref().map(|e| e.text.clone());
        assert_eq!(entry(&app).as_deref(), Some("ab"));
        ctrl(&mut app, 'u');
        assert_eq!(entry(&app).as_deref(), Some(""));
    }

    #[test]
    fn ctrl_u_clears_the_focused_field_of_every_form() {
        // The page and the keys that put the cursor on a text field.
        let forms: [(Page, &[KeyCode]); 7] = [
            (Page::NewProject, &[]),
            (Page::NewProject, &[KeyCode::Down, KeyCode::Down, KeyCode::Down]),
            (Page::AddExisting, &[KeyCode::Home]),
            (Page::DeviceNew, &[]),
            (Page::HarnessNew, &[]),
            (Page::HarnessNew, &[KeyCode::Tab]),
            (Page::NewSession, &[KeyCode::Home, KeyCode::Down]),
        ];
        for (page, keys) in forms {
            let mut app = sample_app();
            app.go(page.clone());
            press_all(&mut app, keys);
            typed(&mut app, "qzj");
            let before = render_text(&mut app, 160, 48);
            assert!(before.contains("qzj"), "{page:?}: {before}");
            ctrl(&mut app, 'x');
            assert_eq!(render_text(&mut app, 160, 48), before, "{page:?}");
            ctrl(&mut app, 'u');
            let after = render_text(&mut app, 160, 48);
            assert!(!after.contains("qzj"), "{page:?}: {after}");
        }
    }

    fn press(app: &mut App, code: KeyCode) {
        app.handle_key(KeyEvent::from(code));
    }

    #[test]
    fn open_and_esc_goes_one_level_up() {
        let mut app = App::new(Box::new(Offline));
        app.go(Page::Projects);
        app.open(Page::Settings);
        if let Some(w) = app.win_mut() {
            w.query.push('a');
            w.peek = true;
        }
        press(&mut app, KeyCode::Esc);
        assert!(app.win().is_some_and(|w| w.query.is_empty() && w.peek));
        press(&mut app, KeyCode::Esc);
        assert!(app.win().is_some_and(|w| !w.peek));
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Projects));
        press(&mut app, KeyCode::Esc);
        assert!(app.win().is_none());
    }

    // The pages of the offline source have no tabs yet, so the step is called directly.
    #[test]
    fn tabs_wrap_round_and_reset_the_selection() {
        let mut app = App::new(Box::new(Offline));
        app.go(Page::Connect);
        app.select(1, 2);
        app.step_tab(2, 3);
        assert_eq!(app.win().map(|w| (w.tab, w.sel)), Some((2, 0)));
        app.step_tab(1, 3);
        assert_eq!(app.win().map(|w| w.tab), Some(0));
    }

    #[test]
    fn another_key_resets_an_armed_dangerous_action() {
        let mut app = App::new(Box::new(Offline));
        let action = "common.too_small";
        let other = KeyEvent::from(KeyCode::Char('a'));
        assert!(!app.dangerous(action));
        app.handle_key(other);
        assert!(app.dangerous(action));
        assert!(!app.dangerous(action));
        app.handle_key(other);
        app.handle_key(other);
        assert!(!app.dangerous(action));
    }
}
