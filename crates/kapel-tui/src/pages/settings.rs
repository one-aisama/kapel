//! The settings page: the look section with the theme and the background colour (R-120, R-121).

use crate::app::App;
use crate::draw::rows::{c, cs, head, item};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::t;
use crate::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

/// Steps the value of the selected row round its choices; the next frame applies it.
fn step(app: &mut App, sel: usize, forward: bool) {
    let (value, count) = match sel {
        0 => (&mut app.theme, theme::THEME_COUNT),
        _ => (&mut app.bg, theme::BG_COUNT),
    };
    let by = if forward { 1 } else { count - 1 };
    *value = (*value + by) % count;
}

/// The page.
pub struct Settings;

impl PageImpl for Settings {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("settings.crumb")
    }

    fn view(&self, app: &App, _win: &Win) -> View {
        let choice = |label: &str, value: String| item(vec![c(t(label)), cs(format!("‹ {value} ›"), theme::bright())]);
        View {
            rows: vec![
                head(t("settings.look")),
                choice("settings.theme", theme::name(app.theme)),
                choice("settings.bg", theme::bg_name(app.theme, app.bg)),
            ],
            hints: hints(&[
                ("↑↓", &t("settings.hint_select")),
                ("←→", &t("settings.hint_value")),
                ("Esc", &t("settings.hint_close")),
            ]),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        step(app, win.sel, true);
    }

    fn form_key(&self, app: &mut App, win: &Win, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Left => step(app, win.sel, false),
            KeyCode::Right => step(app, win.sel, true),
            _ => return false,
        }
        true
    }

    /// A click only selects the row.
    fn row_click(&self, _app: &mut App, _win: &Win, _row: usize) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::hit::Hit;
    use crate::pages::Page;
    use crate::screen;
    use crate::shot::{click, press, sample_app};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;

    fn settings() -> App {
        let mut app = sample_app();
        app.go(Page::Settings);
        app
    }

    /// The background colour of cell 0,0 of a drawn frame.
    fn corner(app: &mut App) -> Color {
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| screen::draw(f, app)).expect("frame");
        terminal.backend().buffer()[(0, 0)].bg
    }

    #[test]
    fn the_background_changes_with_left_right_and_enter() {
        let mut app = settings();
        let first = corner(&mut app);
        press(&mut app, &[KeyCode::Down, KeyCode::Right]);
        let second = corner(&mut app);
        assert_ne!(second, first);
        press(&mut app, &[KeyCode::Left]);
        assert_eq!(corner(&mut app), first);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(corner(&mut app), second);
        press(&mut app, &[KeyCode::Left, KeyCode::Left]);
        assert_eq!(app.bg, theme::BG_COUNT - 1);
    }

    #[test]
    fn the_theme_changes_the_background() {
        let mut app = settings();
        let dark = corner(&mut app);
        press(&mut app, &[KeyCode::Right]);
        assert_ne!(corner(&mut app), dark);
        press(&mut app, &[KeyCode::Left]);
        assert_eq!(corner(&mut app), dark);
        press(&mut app, &[KeyCode::Left]);
        assert_eq!(app.theme, theme::THEME_COUNT - 1);
    }

    #[test]
    fn a_click_only_selects_the_row() {
        let mut app = settings();
        corner(&mut app);
        assert!(click(&mut app, Hit::Row(1)));
        assert_eq!(app.win().map(|w| w.sel), Some(1));
        assert_eq!((app.theme, app.bg), (0, 0));
    }
}
