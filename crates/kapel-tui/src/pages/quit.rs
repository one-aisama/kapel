//! The quit window: closing the interface takes two presses of Enter (R-124).

use crate::app::App;
use crate::draw::rows::{blank, cs, item, text, text_cells};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::t;
use crate::theme;

/// The page.
pub struct Quit;

impl PageImpl for Quit {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("notices.quit_exit")
    }

    fn view(&self, _app: &App, _win: &Win) -> View {
        let exit = vec![
            cs(t("notices.quit_exit"), theme::bold()),
            cs(t("notices.quit_twice"), theme::dim()),
        ];
        let pairs = [
            ("Enter", &*t("notices.hint_close")),
            ("Esc", &*t("notices.quit_cancel")),
        ];
        View {
            small: true,
            rows: vec![
                text_cells(vec![cs(t("notices.quit_question"), theme::bold())]),
                text(t("notices.quit_work")),
                blank(),
                item(exit),
            ],
            hints: hints(&pairs),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, _win: &Win) {
        if app.dangerous("notices.quit_again") {
            app.quit = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Page;
    use crate::shot::{press, render_text, sample_app};
    use ratatui::crossterm::event::KeyCode;

    #[test]
    fn quit_needs_two_presses() {
        let mut app = sample_app();
        app.go(Page::Quit);
        press(&mut app, &[KeyCode::Enter]);
        assert!(!app.quit);
        assert!(render_text(&mut app, 160, 48).contains(&t("notices.quit_again")));
        press(&mut app, &[KeyCode::Enter]);
        assert!(app.quit);
    }
}
