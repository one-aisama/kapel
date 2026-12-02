//! Keys of the interface: the global ones and those of the open window (R-121).

use crate::app::App;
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
        match key.code {
            KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::Char('k') if ctrl => self.go_home(),
            KeyCode::Char('w') if ctrl => self.go(Page::Notices),
            KeyCode::Char('s') if ctrl => self.open_switch(),
            KeyCode::F(1) => self.help = true,
            KeyCode::Left if alt => self.switch_session(-1),
            KeyCode::Right if alt => self.switch_session(1),
            _ if self.stack.is_empty() => input::key(self, key),
            _ => self.modal_key(key),
        }
    }

    /// A key for the top window; text entry modes come first.
    fn modal_key(&mut self, key: KeyEvent) {
        let Some(win) = self.win().cloned() else {
            return;
        };
        let page = implementation(&win.page);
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
        let view = page.view(self, &win);
        let (rows, tabs) = (view.nav_count(), view.tabs.len());
        match key.code {
            KeyCode::Esc => match self.win_mut() {
                Some(w) if !w.query.is_empty() => w.query.clear(),
                Some(w) if w.peek => w.peek = false,
                _ => self.back(),
            },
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
            KeyCode::Char(c) => page.action(self, &win, c),
            _ => {}
        }
    }

    /// Puts the cursor on a position, counted round the rows.
    fn select(&mut self, at: usize, rows: usize) {
        if let Some(w) = self.win_mut() {
            w.sel = at % rows;
        }
    }

    /// Moves forward through the tabs, round the end, and resets the selection.
    fn step_tab(&mut self, step: usize, tabs: usize) {
        if let Some(w) = self.win_mut() {
            w.tab = (w.tab + step) % tabs;
            w.sel = 0;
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
        }
        KeyCode::Backspace => {
            win.query.pop();
        }
        KeyCode::Char(c) => {
            win.query.push(c);
            win.sel = 0;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;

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
