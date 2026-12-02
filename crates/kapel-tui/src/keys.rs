//! Keys of the interface: the global ones and where the others go (R-121).

use crate::app::App;
use crate::pages::Page;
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
            // The keys of an open window do nothing yet.
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;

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
